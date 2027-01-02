package tailcatbridge

import (
	"context"
	"crypto/tls"
	"io"
	"net"
	"net/netip"
	"strconv"
	"sync/atomic"
	"time"

	"github.com/tailscale/tailcat"
)

const (
	// knockEvery spaces the first tries to reach a relay, see knockPause. Each has knockWait, which is less than the second
	// after which the system repeats a lost request: a try that got through late was held back on its way, not lost.
	knockEvery = 100 * time.Millisecond
	knockWait  = 900 * time.Millisecond

	// knockShare is the part of the time without the relay that passes until the next try. That is knockWaited at most
	// while a dial from the start of the gap can still be waiting, and knockSlowest later.
	knockShare   = 20
	knockWaited  = 500 * time.Millisecond
	knockSlowest = 3 * time.Second

	// knockLook is how much longer the other tries are watched once one got through.
	knockLook = 20 * time.Millisecond

	// knockMissed is how much older than the one that got through a try without an answer must be to show that the relay
	// was out of reach. A single packet can always get lost.
	knockMissed = 2 * knockEvery

	// knockMaxTrip is the slowest line, by an answer through the tunnel, on which a try gets through within knockWait.
	knockMaxTrip = time.Second
)

// knocked is a relay that can be reached. lost says that it was out of reach before and what was sent meanwhile is gone,
// held that it arrives now, after a stall of the network or the relay. Neither is set when there was no try to tell it by;
// then the way to the relay was free at least since sent, when the try that got through began.
type knocked struct {
	lost, held bool
	sent       time.Time
}

// relayGap is a time in which the relay did not answer.
type relayGap struct {
	since time.Time
	// usual is how long an answer through the tunnel takes otherwise, in nanoseconds. The next check sets it while a knock
	// of the one before may still read it.
	usual atomic.Int64
	// silent is whether the relay's system took a connection meanwhile and the relay said nothing on it.
	silent atomic.Bool
}

// knockPause is the time between two tries when the relay is out of reach since since.
//
// CDXC:RemotePairing 2027-01-01 WHY:
// A try every 100 ms for as long as the network was gone asked the relay eight times as often as the library alone does, all of it battery. The longer a gap already lasts, the less likely it ends this moment, and the less a little more waiting matters: a twentieth of it makes about 100 tries in the first minute and 20 in each one after.
func knockPause(since time.Time) time.Duration {
	away, most := time.Since(since), knockSlowest
	if away < pathPingTimeout+reachabilityTimeout {
		most = knockWaited
	}
	return min(max(knockEvery, away/knockShare), most)
}

// knockRelay tries to reach the relay at one of addresses until it answers or ctx ends. A variable so tests can keep a
// relay out of reach.
var knockRelay = func(ctx context.Context, addresses []string, gap *relayGap, knocks chan<- knocked) {
	dialer := net.Dialer{Timeout: knockWait}
	knock(ctx, addresses, gap, knocks, func(ctx context.Context, address string) (net.Conn, error) {
		return dialer.DialContext(ctx, "tcp", address)
	}, greet)
}

// onlyFirst is a connection that is over once something came through it.
type onlyFirst struct {
	net.Conn
	heard bool
}

func (c *onlyFirst) Read(p []byte) (int, error) {
	n, err := c.Conn.Read(p)
	if n > 0 {
		c.heard, n, err = true, 0, io.EOF
	}
	return n, err
}

// greet begins a TLS connection and reports whether the other side did anything with it before ctx ended. What it says is
// neither read nor trusted, and nothing of this phone is sent.
func greet(ctx context.Context, conn net.Conn, address string) bool {
	host, _, err := net.SplitHostPort(address)
	if err != nil {
		return false
	}
	c := &onlyFirst{Conn: conn}
	_ = tls.Client(c, &tls.Config{ServerName: host}).HandshakeContext(ctx)
	return c.heard || ctx.Err() == nil
}

// knock tells knocks once the relay can be reached.
//
// CDXC:RemotePairing 2027-01-01 WHY:
// A silent tunnel does not tell whether only its relay connection is gone or the whole network. Making the connection again helps in the first case; in the second it throws away one that would have gone on after a short stall, and the library then tries the relay only every 1.5 s, so the tunnel came back up to a second after the network. Opening a connection tells the two apart and notices at once when the network is back. Which tries get through then tells a stall from a loss: after a stall the oldest one does, after a loss only those sent since.
//
// CDXC:RemotePairing 2027-01-01 WHY:
// A system accepts connections also while the relay behind it says nothing. That looked like a dead relay connection, and one that would have gone on after a stall of 3 s was thrown away: 1.5 s instead of 0.3 s. So a try that got through at once counts only when the relay answers on it.
func knock(ctx context.Context, addresses []string, gap *relayGap, knocks chan<- knocked, dial func(ctx context.Context, address string) (net.Conn, error), greet func(ctx context.Context, conn net.Conn, address string) bool) {
	for ctx.Err() == nil {
		got, ok := reach(ctx, addresses, gap, dial)
		if !ok {
			return
		}
		if !got.lost && !got.held {
			// A relay behind another machine needs up to three ways there and back for its first word.
			asked, slow := time.Now(), 3*got.took+knockMissed
			ask, cancel := context.WithTimeout(ctx, max(knockWait, slow))
			answered := greet(ask, got.conn, got.address)
			cancel()
			if ctx.Err() != nil {
				// Nobody waits for it any more, and that it was cut short says nothing about the relay.
				_ = got.conn.Close()
				return
			}
			got.held = gap.silent.Load() || time.Since(asked) > slow
			if !answered {
				gap.silent.Store(true)
				_ = got.conn.Close()
				continue
			}
		}
		_ = got.conn.Close()
		select {
		case knocks <- got.knocked:
		case <-ctx.Done():
		}
		return
	}
}

// through is a try that opened a connection, which took that long.
type through struct {
	knocked
	conn    net.Conn
	address string
	took    time.Duration
}

// reach tries until one gets through.
func reach(ctx context.Context, addresses []string, gap *relayGap, dial func(ctx context.Context, address string) (net.Conn, error)) (first through, ok bool) {
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	type try struct {
		round   int
		address string
		conn    net.Conn
		err     error
	}
	ended := make(chan try)
	// open are the tries of each round that have not ended.
	open := map[int]int{}
	var sentAt []time.Time
	send := func() {
		round := len(sentAt)
		sentAt = append(sentAt, time.Now())
		for _, address := range addresses {
			open[round]++
			go func() {
				conn, err := dial(ctx, address)
				select {
				case ended <- try{round, address, conn, err}:
				case <-ctx.Done():
					if err == nil {
						_ = conn.Close()
					}
				}
			}()
		}
	}
	got, others := -1, 0
	send()
	again := time.NewTimer(knockPause(gap.since))
	defer again.Stop()
	var looked <-chan time.Time
	for {
		select {
		case t := <-ended:
			if open[t.round]--; open[t.round] <= 0 || t.err == nil {
				delete(open, t.round)
			}
			switch {
			case t.err != nil:
			case got < 0:
				got, looked = t.round, time.After(knockLook)
				first = through{conn: t.conn, address: t.address, took: time.Since(sentAt[got])}
				first.sent = sentAt[got]
			default:
				_ = t.conn.Close()
				if t.round != got {
					others++
				}
			}
		case <-looked:
			for round := range open {
				first.lost = first.lost || sentAt[got].Sub(sentAt[round]) >= knockMissed
			}
			// A request that gets lost is repeated only after knockWait, so one that took long was held back.
			first.held = !first.lost && (others > 0 || first.took > time.Duration(gap.usual.Load())+knockMissed)
			return first, true
		case <-again.C:
			if got < 0 && !networkGone.Load() {
				send()
			}
			again.Reset(knockPause(gap.since))
		case <-ctx.Done():
			if first.conn != nil {
				_ = first.conn.Close()
			}
			return through{}, false
		}
	}
}

// meetRelay finds out whether knocks can reach the relay on this network at all: a check relies on them only then.
func (f *forward) meetRelay() {
	ctx, cancel := context.WithTimeout(f.ctx, pathPingTimeout)
	defer cancel()
	var dialer net.Dialer
	for _, address := range relayAddresses(f.token) {
		if conn, err := dialer.DialContext(ctx, "tcp", address); err == nil {
			_ = conn.Close()
			f.relayMet.Store(true)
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
