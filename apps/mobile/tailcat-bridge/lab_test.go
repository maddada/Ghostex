package tailcatbridge

// A relay, a computer's tailcat server and a phone's bridge in one process, with a relay link the tests can silence.
// Run it with a delay on the loopback device to count round trips:
//
//	go test -c -race -o bridge.test . && unshare -Urn sh -c \
//	  'ip link set lo up; tc qdisc add dev lo root netem delay 25ms; ./bridge.test -test.v -test.run Lab'
//
// With LAB_LOSES=1 a silence loses every packet, as out of reach of the network; without it they arrive late, as in a
// stall. That needs nft and a network of its own, as above.

import (
	"crypto/tls"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/tailscale/tailcat"
	"tailscale.com/derp/derpserver"
	"tailscale.com/envknob"
	"tailscale.com/net/stun/stuntest"
	"tailscale.com/tailcfg"
	"tailscale.com/types/key"
	"tailscale.com/types/logger"
)

const (
	labEchoPort   = 22
	labSecondPort = 58744

	// labAskLarge as the first byte of a message asks the computer for labLargeAnswer bytes; everything else comes back.
	labAskLarge    = 'L'
	labLargeAnswer = 90_000
)

// lab is one computer behind one relay.
type lab struct {
	t *testing.T
	// link is the phone's way to the relay.
	link *pausableLink
	// address is what the phone dials: the computer's address with the relay behind link.
	address string
	server  *tailcat.Server
	key     *tailcat.PrivateKey
	region  *tailcfg.DERPRegion
}

func newLab(t *testing.T, regionID int64) *lab {
	t.Helper()
	return newLabOn(t, regionID, "127.0.0.1")
}

// overRelayOnly is for the tests about the relay path; on one computer a direct path would win at once. Set once: a
// tunnel of an earlier lab may be reading it.
var overRelayOnly = sync.OnceFunc(func() { envknob.Setenv("TS_DEBUG_NEVER_DIRECT_UDP", "true") })

// newLabOn names the relay, so two labs can count as two relays.
func newLabOn(t *testing.T, regionID int64, relayHost string) *lab {
	t.Helper()
	overRelayOnly()
	forgetSilentRelays()
	d := derpserver.New(key.NewNode(), logger.Discard)
	relay := httptest.NewUnstartedServer(derpserver.Handler(d))
	relay.Config.ErrorLog = log.New(io.Discard, "", 0)
	relay.Config.TLSNextProto = map[string]func(*http.Server, *tls.Conn, http.Handler){}
	relay.StartTLS()
	relayAddr := relay.Listener.Addr().(*net.TCPAddr)
	link := newPausableLink(t, relayAddr.String())
	// Without a UDP answer from its relay the library waits 3 s before a computer connects to it.
	stun, stopStun := stuntest.Serve(t)
	regionAt := func(port int) *tailcfg.DERPRegion {
		return &tailcfg.DERPRegion{
			RegionID:   tailcfg.DERPRegionID(regionID),
			RegionCode: "lab",
			Nodes: []*tailcfg.DERPNode{{
				Name: "lab", RegionID: tailcfg.DERPRegionID(regionID), HostName: relayHost, IPv4: "127.0.0.1",
				IPv6: "none", DERPPort: port, STUNPort: stun.Port, InsecureForTests: true,
			}},
		}
	}
	l := &lab{t: t, link: link, key: tailcat.NewPrivateKey(), region: regionAt(relayAddr.Port)}
	l.startServer()
	info, err := tailcat.ParseAddr(l.server.TailcatAddr())
	if err != nil {
		t.Fatal(err)
	}
	info.Region = []*tailcfg.DERPRegion{regionAt(link.port())}
	l.address = string(info.Addr())
	t.Cleanup(func() {
		StopAll()
		l.server.Close()
		link.close()
		relay.CloseClientConnections()
		relay.Close()
		d.Close()
		stopStun()
	})
	return l
}

func (l *lab) startServer() {
	l.t.Helper()
	l.server = &tailcat.Server{
		Key: l.key.Private, PresharedKey: l.key.Public.PresharedKey, Region: l.region, Logf: logger.Discard,
		OnTCP: func(port uint16) func(net.Conn) {
			if port != labEchoPort && port != labSecondPort {
				return nil
			}
			return func(c net.Conn) {
				defer c.Close()
				buf := make([]byte, 32<<10)
				for {
					n, err := c.Read(buf)
					answer := buf[:n]
					if n > 0 && buf[0] == labAskLarge {
						answer = make([]byte, labLargeAnswer)
					}
					if _, werr := c.Write(answer); err != nil || werr != nil {
						return
					}
				}
			}
		},
	}
	if err := l.server.Start(); err != nil {
		l.t.Fatal(err)
	}
}

// restartServer is the computer's tailcat helper starting again: it forgets every phone.
func (l *lab) restartServer() {
	l.server.Close()
	l.startServer()
}

func dialEcho(t *testing.T, port int) net.Conn {
	t.Helper()
	c, err := net.Dial("tcp", net.JoinHostPort("127.0.0.1", itoa(port)))
	if err != nil {
		t.Fatal(err)
	}
	return c
}

func itoa(port int) string { return (&net.TCPAddr{Port: port}).String()[1:] }

// echo sends one byte and waits for it, and returns how long that took.
func echo(t *testing.T, c net.Conn, limit time.Duration) time.Duration {
	t.Helper()
	start := time.Now()
	_ = c.SetDeadline(start.Add(limit))
	if _, err := c.Write([]byte{'x'}); err != nil {
		t.Fatalf("echo write after %v: %v", elapsed(start), err)
	}
	if _, err := io.ReadFull(c, make([]byte, 1)); err != nil {
		t.Fatalf("echo read after %v: %v", elapsed(start), err)
	}
	return time.Since(start)
}

// loopbackRTT is the round trip the loopback device adds, so a time can be told in round trips.
func loopbackRTT(t *testing.T) time.Duration {
	t.Helper()
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer l.Close()
	start := time.Now()
	c, err := net.Dial("tcp", l.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	c.Close()
	return time.Since(start)
}

// pausableLink is a TCP path to the relay. cut makes every connection open now fall silent, the way a path does when
// the phone changes networks: nothing is closed and nothing arrives. New connections work. hold stops everything, new
// connections too, and later lets it arrive.
type pausableLink struct {
	listener net.Listener
	target   string
	mu       sync.Mutex
	open     map[*linkConn]bool
	refusing bool
	dials    int
	// held is closed when hold ends; nil without one.
	held chan struct{}
}

type linkConn struct {
	link *pausableLink
	a, b net.Conn
	mu   sync.Mutex
	cut  bool
}

func newPausableLink(t *testing.T, target string) *pausableLink {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	l := &pausableLink{listener: listener, target: target, open: map[*linkConn]bool{}}
	go l.accept()
	return l
}

func (l *pausableLink) port() int { return l.listener.Addr().(*net.TCPAddr).Port }

func (l *pausableLink) accept() {
	for {
		a, err := l.listener.Accept()
		if err != nil {
			return
		}
		l.mu.Lock()
		l.dials++
		refusing := l.refusing
		l.mu.Unlock()
		if refusing {
			a.Close()
			continue
		}
		b, err := net.Dial("tcp", l.target)
		if err != nil {
			a.Close()
			continue
		}
		c := &linkConn{link: l, a: a, b: b}
		l.mu.Lock()
		l.open[c] = true
		l.mu.Unlock()
		go c.pump(a, b)
		go c.pump(b, a)
	}
}

func (c *linkConn) isCut() bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.cut
}

func (c *linkConn) pump(from, to net.Conn) {
	buf := make([]byte, 32<<10)
	trace := os.Getenv("LAB_TRACE") != ""
	for {
		n, err := from.Read(buf)
		if trace {
			log.Printf("LINK %s from the phone %v, cut %v: %d bytes, %v", c.a.RemoteAddr(), from == c.a, c.isCut(), n, err)
		}
		c.link.waitHeld()
		if c.isCut() {
			// Silent: read on so nothing backs up, deliver nothing, close nothing.
			if err != nil {
				return
			}
			continue
		}
		if n > 0 {
			if _, werr := to.Write(buf[:n]); werr != nil {
				err = werr
			}
		}
		if err != nil {
			if !c.isCut() {
				c.a.Close()
				c.b.Close()
			}
			return
		}
	}
}

// cut silences every connection open now.
func (l *pausableLink) cut() {
	l.mu.Lock()
	defer l.mu.Unlock()
	for c := range l.open {
		c.mu.Lock()
		c.cut = true
		c.mu.Unlock()
		delete(l.open, c)
	}
}

// hold lets nothing through in either direction, as in a gap of the network, until it is called with false.
func (l *pausableLink) hold(on bool) {
	if os.Getenv("LAB_LOSES") != "" {
		l.lose(on)
		return
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	if on && l.held == nil {
		l.held = make(chan struct{})
	} else if !on && l.held != nil {
		close(l.held)
		l.held = nil
	}
}

// stallNetwork holds back every packet of this network for a while and delivers them all at its end, as a phone's radio
// does. It needs the delay on the loopback device (LAB_DELAY=50ms says how long), and stalls everything in the process.
func stallNetwork(lasts time.Duration) {
	delay, err := time.ParseDuration(os.Getenv("LAB_DELAY"))
	if err != nil {
		panic(err)
	}
	set := func(d time.Duration) {
		if said, err := exec.Command("tc", "qdisc", "change", "dev", "lo", "root", "netem", "delay", fmt.Sprintf("%dus", d.Microseconds()), "limit", "20000").CombinedOutput(); err != nil {
			panic(fmt.Sprintf("tc: %v: %s", err, said))
		}
	}
	for end := time.Now().Add(lasts); ; time.Sleep(10 * time.Millisecond) {
		left := time.Until(end)
		set(max(left, 0) + delay)
		if left <= 0 {
			return
		}
	}
}

// lose drops every packet to and from the link's port. Who sent one learns nothing and sends it again in its own time.
func (l *pausableLink) lose(on bool) {
	table := fmt.Sprintf("inet lab%d", l.port())
	rules := "delete table " + table + "\n"
	if on {
		rules = fmt.Sprintf("table %s {\ncounter tries {\n}\ncounter sent {\n}\nchain gap {\ntype filter hook input priority 0;\ntcp dport %d tcp flags & (syn|ack) == syn counter name tries\ntcp dport %d counter name sent\ntcp dport %d drop\ntcp sport %d drop\n}\n}\n", table, l.port(), l.port(), l.port(), l.port())
	}
	nft := exec.Command("nft", "-f", "-")
	nft.Stdin = strings.NewReader(rules)
	if said, err := nft.CombinedOutput(); err != nil {
		panic(fmt.Sprintf("nft: %v: %s", err, said))
	}
}

func (l *pausableLink) waitHeld() {
	l.mu.Lock()
	held := l.held
	l.mu.Unlock()
	if held != nil {
		<-held
	}
}

func (l *pausableLink) refuse(on bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.refusing = on
}

func (l *pausableLink) dialCount() int {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.dials
}

func (l *pausableLink) close() { l.listener.Close() }

// usePhoneKey gives the bridge the lasting key the app loads at its start.
func usePhoneKey(t *testing.T) {
	t.Helper()
	if _, err := UseClientKeyFile(filepath.Join(t.TempDir(), "client.key")); err != nil {
		t.Fatal(err)
	}
}

func mustStart(t *testing.T, l *lab, id string) int {
	t.Helper()
	port, err := StartForward(id, l.address, labEchoPort)
	if err != nil {
		t.Fatal(err)
	}
	return port
}
