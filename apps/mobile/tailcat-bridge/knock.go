package tailcatbridge

import (
	"context"
	"net"
	"net/netip"
	"strconv"
	"time"

	"github.com/tailscale/tailcat"
)

const (
	// knockEvery spaces the tries to reach a relay. Each has knockWait, which is less than the second after which the
	// system repeats a lost request: a try that got through late was held back on its way, not lost.
	knockEvery = 100 * time.Millisecond
	knockWait  = 900 * time.Millisecond

	// knockLook is how much longer the other tries are watched once one got through.
	knockLook = 20 * time.Millisecond

	// knockMissed is how many tries in a row without an answer show that the relay was out of reach.
	knockMissed = 2

	// knockMaxTrip is the slowest link on which a try can be told from a lost one.
	knockMaxTrip = 700 * time.Millisecond
)

// knocked is a relay that opened a connection. lost says that it was out of reach before and what was sent meanwhile is
// gone; after a stall of the network it arrives instead.
type knocked struct{ lost bool }

// knockRelay tries to open a connection to the relay at one of addresses until one gets through or ctx ends. A variable
// so tests can keep a relay out of reach.
var knockRelay = func(ctx context.Context, addresses []string, knocks chan<- knocked) {
	dialer := net.Dialer{Timeout: knockWait}
	knock(ctx, addresses, knocks, func(ctx context.Context, address string) error {
		conn, err := dialer.DialContext(ctx, "tcp", address)
		if err == nil {
			_ = conn.Close()
		}
		return err
	})
}

// knock tells knocks once a try got through.
//
// CDXC:RemotePairing 2027-01-01 WHY:
// A silent tunnel does not tell whether only its relay connection is gone or the whole network. Making the connection again helps in the first case; in the second it throws away one that would have gone on after a short stall, and the library then tries the relay only every 1.5 s, so the tunnel came back up to a second after the network. Opening a connection tells the two apart and notices at once when the network is back. Which tries get through then tells a stall from a loss: after a stall the oldest one does, after a loss only those sent since.
func knock(ctx context.Context, addresses []string, knocks chan<- knocked, dial func(ctx context.Context, address string) error) {
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	type try struct {
		round int
		err   error
	}
	ended := make(chan try)
	// open are the tries of each round that have not ended.
	open := map[int]int{}
	send := func(round int) {
		for _, address := range addresses {
			open[round]++
			go func() {
				err := dial(ctx, address)
				select {
				case ended <- try{round, err}:
				case <-ctx.Done():
				}
			}()
		}
	}
	round, through := 0, -1
	send(round)
	again := time.NewTicker(knockEvery)
	defer again.Stop()
	var looked <-chan time.Time
	for {
		select {
		case t := <-ended:
			if open[t.round]--; open[t.round] <= 0 || t.err == nil {
				delete(open, t.round)
			}
			if t.err == nil && through < 0 {
				through, looked = t.round, time.After(knockLook)
			}
		case <-looked:
			missed := 0
			for round := range open {
				if round < through {
					missed++
				}
			}
			select {
			case knocks <- knocked{lost: missed >= knockMissed}:
			case <-ctx.Done():
			}
			return
		case <-again.C:
			if through < 0 {
				round++
				send(round)
			}
		case <-ctx.Done():
			return
		}
	}
}

// relayAddresses are where the relay of a computer's address listens, by number where that is known. An address that
// only gives the number of a public relay has none.
func relayAddresses(address string) []string {
	info, err := tailcat.ParseAddr(tailcat.Addr(withKnownRelay(address)))
	if err != nil {
		return nil
	}
	var named []string
	for _, region := range info.Region {
		if region == nil {
			continue
		}
		for _, node := range region.Nodes {
			if node == nil || node.STUNOnly {
				continue
			}
			port := "443"
			if node.DERPPort != 0 {
				port = strconv.Itoa(node.DERPPort)
			}
			var numbered []string
			for _, ip := range []string{node.IPv4, node.IPv6} {
				if _, err := netip.ParseAddr(ip); err == nil {
					numbered = append(numbered, net.JoinHostPort(ip, port))
				}
			}
			if len(numbered) > 0 {
				return numbered
			}
			if node.HostName != "" && named == nil {
				named = []string{net.JoinHostPort(node.HostName, port)}
			}
		}
	}
	return named
}
