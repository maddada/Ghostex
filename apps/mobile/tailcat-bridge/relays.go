package tailcatbridge

import (
	"context"
	"encoding/json"
	"log"
	"net"
	"net/netip"
	"os"
	"sync"
	"time"

	"github.com/tailscale/tailcat"
	"tailscale.com/tailcfg"
)

// relayLookupTimeout bounds the lookup that keeps a relay's addresses fresh. It runs beside a connected tunnel.
const relayLookupTimeout = 10 * time.Second

// silentRelayFor is how long a relay that stayed silent while another one answered gets no head start.
const silentRelayFor = 10 * time.Minute

// relayIPs are the addresses a relay's hostname had when a tunnel last connected through it.
type relayIPs struct {
	V4 string `json:"v4,omitempty"`
	V6 string `json:"v6,omitempty"`
	// SilentAt is when it stayed silent while another relay answered, in Unix seconds; 0 since it answered.
	SilentAt int64 `json:"silentAt,omitempty"`
}

var relays = struct {
	sync.Mutex
	file  string
	known map[string]relayIPs
}{known: map[string]relayIPs{}}

// lookupRelay finds a relay's addresses. A variable so tests need no network.
var lookupRelay = func(ctx context.Context, host string) ([]netip.Addr, error) {
	return net.DefaultResolver.LookupNetIP(ctx, "ip", host)
}

// useRelayFile loads the relays' addresses kept by earlier runs of the app and keeps later ones there.
func useRelayFile(path string) {
	relays.Lock()
	defer relays.Unlock()
	relays.file = path
	text, err := os.ReadFile(path)
	if err != nil {
		return
	}
	var kept map[string]relayIPs
	if json.Unmarshal(text, &kept) != nil {
		return
	}
	for host, ips := range kept {
		if _, ok := relays.known[host]; !ok {
			relays.known[host] = ips
		}
	}
}

// namedRelays are an address's relay nodes that only have a hostname.
func namedRelays(info *tailcat.ConnInfo) []string {
	var hosts []string
	for _, region := range info.Region {
		for _, node := range region.Nodes {
			if onlyNamed(node) {
				hosts = append(hosts, node.HostName)
			}
		}
	}
	return hosts
}

func onlyNamed(node *tailcfg.DERPNode) bool {
	if node == nil || node.HostName == "" || node.IPv4 != "" || node.IPv6 != "" {
		return false
	}
	_, err := netip.ParseAddr(node.HostName)
	return err != nil
}

// withKnownRelay returns address with its relay's last known IP addresses in front of the hostname.
//
// CDXC:RemotePairing 2026-12-30 WHY:
// A Ghostex relay address names its relay by hostname only, so every new relay connection began with a DNS lookup inside tailcat's 1.5 s per try. Right after a network change that lookup is the first thing to get lost, and a phone's resolver asks again only after 5 s. The address the relay had last time is tried first now; the hostname stays behind it as the next node, and TLS still checks the relay's certificate against the hostname, so a wrong address can cost time but not reach another relay.
func withKnownRelay(address string) string {
	info, err := tailcat.ParseAddr(tailcat.Addr(address))
	if err != nil {
		return address
	}
	relays.Lock()
	defer relays.Unlock()
	changed := false
	for _, region := range info.Region {
		var nodes []*tailcfg.DERPNode
		for _, node := range region.Nodes {
			if ips, ok := knownIPs(node); ok {
				direct := node.Clone()
				direct.IPv4, direct.IPv6 = "none", "none"
				if ips.V4 != "" {
					direct.IPv4 = ips.V4
				}
				if ips.V6 != "" {
					direct.IPv6 = ips.V6
				}
				nodes = append(nodes, direct)
				changed = true
			}
			nodes = append(nodes, node)
		}
		region.Nodes = nodes
	}
	if !changed {
		return address
	}
	return string(info.Addr())
}

// knownIPs are what node's relay had last time. Callers hold relays.
func knownIPs(node *tailcfg.DERPNode) (relayIPs, bool) {
	if !onlyNamed(node) {
		return relayIPs{}, false
	}
	ips, ok := relays.known[node.HostName]
	return ips, ok && (ips.V4 != "" || ips.V6 != "")
}

// rememberRelay looks up the relay of an address that just connected, for the next connection.
func rememberRelay(address string) {
	info, err := tailcat.ParseAddr(tailcat.Addr(address))
	if err != nil {
		return
	}
	for _, host := range namedRelays(&info) {
		ctx, cancel := context.WithTimeout(context.Background(), relayLookupTimeout)
		found, err := lookupRelay(ctx, host)
		cancel()
		if err != nil {
			continue
		}
		var ips relayIPs
		for _, ip := range found {
			ip = ip.Unmap()
			if ip.Is4() && ips.V4 == "" {
				ips.V4 = ip.String()
			} else if ip.Is6() && ips.V6 == "" {
				ips.V6 = ip.String()
			}
		}
		keepRelay(host, ips)
	}
}

// forgetRelay drops what is known about an address's relay, after a dial that did not get through.
func forgetRelay(address string) {
	info, err := tailcat.ParseAddr(tailcat.Addr(address))
	if err != nil {
		return
	}
	for _, host := range namedRelays(&info) {
		keepRelay(host, relayIPs{})
	}
}

func keepRelay(host string, ips relayIPs) {
	relays.Lock()
	defer relays.Unlock()
	ips.SilentAt = relays.known[host].SilentAt
	keepRelaysLocked(map[string]relayIPs{host: ips})
}

// noteRelay keeps whether address's relay stayed silent while another one answered, or answered itself.
//
// CDXC:RemotePairing 2026-12-31 WHY:
// With the preferred relay down every connect waited out its head start, after a restart of the app too. For ten minutes the next address starts together with it instead. It is still asked: the note costs nothing when it is wrong, and whichever answers is used, after the same checks.
func noteRelay(address string, silent bool) {
	host := relayName(address)
	if host == "unknown" {
		return
	}
	relays.Lock()
	defer relays.Unlock()
	known := relays.known[host]
	known.SilentAt = 0
	if silent {
		known.SilentAt = time.Now().Unix()
	}
	keepRelaysLocked(map[string]relayIPs{host: known})
}

func relaySilentLately(address string) bool {
	relays.Lock()
	defer relays.Unlock()
	at := relays.known[relayName(address)].SilentAt
	ago := time.Since(time.Unix(at, 0))
	return at != 0 && ago >= 0 && ago < silentRelayFor
}

// forgetSilentRelays gives every relay its head start back: another network may reach it.
func forgetSilentRelays() {
	relays.Lock()
	defer relays.Unlock()
	changed := map[string]relayIPs{}
	for host, known := range relays.known {
		known.SilentAt = 0
		changed[host] = known
	}
	keepRelaysLocked(changed)
}

// keepRelaysLocked changes what is known about relays and writes it down when it is new. Callers hold relays.
func keepRelaysLocked(changed map[string]relayIPs) {
	same := true
	for host, ips := range changed {
		if relays.known[host] == ips {
			continue
		}
		same = false
		if ips == (relayIPs{}) {
			delete(relays.known, host)
		} else {
			relays.known[host] = ips
		}
	}
	if same || relays.file == "" {
		return
	}
	encoded, err := json.Marshal(relays.known)
	if err == nil {
		partial := relays.file + ".partial"
		if err = os.WriteFile(partial, encoded, 0o600); err == nil {
			err = os.Rename(partial, relays.file)
		}
	}
	if err != nil {
		log.Printf("tailcat: could not keep the relay addresses: %v", err)
	}
}
