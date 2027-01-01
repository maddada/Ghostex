package tailcatbridge

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/netip"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/tailscale/tailcat"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tailcfg"
	"tailscale.com/types/ipproto"
	"tailscale.com/types/key"
)

// The repair reaches unexported fields by name; a library update that moves them must fail here, not on a phone.
func TestEngineFieldsAreThere(t *testing.T) {
	l := newLab(t, 911)
	usePhoneKey(t)
	mustStart(t, l, "fields")
	f := currentForward(t, "fields")
	client, ok := f.client.(clientTunnel)
	if !ok {
		t.Fatalf("the tunnel is a %T", f.client)
	}
	if client.system() == nil {
		t.Fatal("tailcat.Client no longer has startMu, lb or lb.sys")
	}
	if client.wireguard() == nil {
		t.Fatal("the engine no longer has wgdev")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if err := client.SessionPing(ctx); err != nil {
		t.Fatalf("session ping: %v", err)
	}
	// The computer drops a request that comes within 20 ms of the one before (renewSession).
	time.Sleep(50 * time.Millisecond)
	before := time.Now()
	client.RenewSession()
	if err := client.SessionPing(ctx); err != nil {
		t.Fatalf("session ping after renewing the session: %v", err)
	}
	if !client.SessionSince(before) {
		t.Fatal("the session ping was answered in the old session")
	}
	if n := dropUnsent(client.system().MagicSock.Get()); n != 1 {
		t.Fatalf("%d relay connections would end with their close: magicsock.Conn no longer has mu or activeDerp.c, or derphttp.Client no longer mu or netConn", n)
	}
	if heard := client.RelayHeard(); heard.IsZero() || time.Since(heard) > 20*time.Second {
		t.Fatalf("the relay was last heard at %v", heard)
	}
}

func currentForward(t *testing.T, id string) *forward {
	t.Helper()
	mu.Lock()
	defer mu.Unlock()
	f := current[id]
	if f == nil {
		t.Fatalf("no tunnel for %s", id)
	}
	return f
}

func TestNetworkChangeKeepsOpenConnections(t *testing.T) {
	l := newLab(t, 912)
	usePhoneKey(t)
	c := dialEcho(t, mustStart(t, l, "handover"))
	echo(t, c, 10*time.Second)
	before := currentForward(t, "handover")
	for range 2 {
		l.link.cut()
		NetworkChanged(true)
		echo(t, c, 10*time.Second)
	}
	if currentForward(t, "handover") != before {
		t.Fatal("the tunnel was replaced")
	}
}

func TestOfflineStopsDiallingTheRelay(t *testing.T) {
	l := newLab(t, 913)
	usePhoneKey(t)
	c := dialEcho(t, mustStart(t, l, "airplane"))
	echo(t, c, 10*time.Second)
	heedNetworkDown(t, currentForward(t, "airplane").client.(clientTunnel))
	NetworkChanged(false)
	l.link.cut()
	time.Sleep(300 * time.Millisecond)
	dials := l.link.dialCount()
	time.Sleep(3 * time.Second)
	if now := l.link.dialCount(); now != dials {
		t.Fatalf("%d relay dials without a network", now-dials)
	}

	// A dial may still try; what it began ends with it.
	t.Cleanup(func() { networkGone.Store(false) })
	l.link.refuse(true)
	if got := readCheck(t, "airplane"); got.Alive {
		t.Fatal("it answers without a network")
	}
	time.Sleep(300 * time.Millisecond)
	dials = l.link.dialCount()
	time.Sleep(3 * time.Second)
	if now := l.link.dialCount(); now != dials {
		t.Fatalf("%d relay dials without a network after a check", now-dials)
	}
	l.link.refuse(false)
	NetworkChanged(true)
	echo(t, c, 10*time.Second)
}

func TestKnocksGetFewerWithTheTimeAway(t *testing.T) {
	tries := 0
	for at := time.Duration(0); at < time.Minute; tries++ {
		at += knockPause(time.Now().Add(-at))
	}
	if tries < 60 || tries > 110 {
		t.Fatalf("%d tries in the first minute", tries)
	}
	if pause := knockPause(time.Now()); pause != knockEvery {
		t.Fatalf("the first pause is %v", pause)
	}
}

// countedPings is a tunnel nothing comes through, which counts what a check sends into it.
type countedPings struct {
	lateRelay
	pings, hellos atomic.Int32
}

func (c *countedPings) Ping(ctx context.Context) (tailcat.PingResult, error) {
	c.hellos.Add(1)
	return c.lateRelay.Ping(ctx)
}

func (c *countedPings) SessionPing(ctx context.Context) error {
	c.pings.Add(1)
	return c.lateRelay.SessionPing(ctx)
}

func TestLongCheckSendsFewPings(t *testing.T) {
	var c *countedPings
	before := newTunnel
	newTunnel = func(id, token string, k key.NodePrivate) tunnel {
		c = &countedPings{lateRelay: lateRelay{deafTunnel: deafTunnel{tunnel: before(id, token, k)}}}
		return c
	}
	t.Cleanup(func() { newTunnel = before })
	l := newLab(t, 943)
	usePhoneKey(t)
	echo(t, dialEcho(t, mustStart(t, l, "few")), 10*time.Second)
	f := currentForward(t, "few")
	keepRelayAway(t, true)
	f.forgetAnswer()
	c.deaf.Store(true)
	c.pings.Store(0)
	c.hellos.Store(0)
	start := time.Now()
	if got := readCheck(t, "few"); got.Alive {
		t.Fatal("it answers")
	}
	pings, hellos, took := c.pings.Load(), c.hellos.Load(), time.Since(start)
	if most := int32(2*pingsAhead + took/pingLater); pings < pingsAhead || pings > most || hellos > 2*pingsAhead {
		t.Fatalf("%d pings and %d hellos in %v", pings, hellos, took)
	}
}

func TestEveryWaitLeavesTimeForAnAnswer(t *testing.T) {
	for _, trip := range []time.Duration{30, 300, 900, 1800} {
		trip *= time.Millisecond
		f := &forward{}
		for _, note := range []func(){func() { f.noteHello(3 * trip) }, func() { f.noteRoundTrip(trip) }} {
			note()
			if f.checkLimit() <= trip || f.repairWait() <= 2*trip {
				t.Errorf("an answer takes %v: a check waits %v, a repair %v", trip, f.checkLimit(), f.repairWait())
			}
		}
	}
}

// heedNetworkDown makes the library go by SetNetworkUp, as on a phone; in a test it takes the network for up. The
// library's goroutines read the field meanwhile, and its tests set it only on a connection of their own.
//
//go:norace
func heedNetworkDown(t *testing.T, client clientTunnel) {
	heed := field[bool](reflect.ValueOf(client.system().MagicSock.Get()), "checkNetworkUpDuringTests")
	if heed == nil {
		t.Fatal("magicsock.Conn no longer has checkNetworkUpDuringTests")
	}
	*heed = true
}

func TestConnectionOverALinkThatJustDiedIsAnswered(t *testing.T) {
	l := newLab(t, 934)
	usePhoneKey(t)
	port := mustStart(t, l, "just")
	echo(t, dialEcho(t, port), 10*time.Second)
	before := currentForward(t, "just")
	l.link.cut()
	start := time.Now()
	echo(t, dialEcho(t, port), 10*time.Second)
	if took := time.Since(start); took > 4*time.Second {
		t.Fatalf("took %v", took)
	}
	if currentForward(t, "just") != before {
		t.Fatal("the tunnel was replaced")
	}
	t.Logf("answered after %v", elapsed(start))
}

func TestSessionIsAskedWhileAHelloHoldsTheClient(t *testing.T) {
	l := newLab(t, 935)
	usePhoneKey(t)
	mustStart(t, l, "busy")
	client := currentForward(t, "busy").client.(clientTunnel)
	starting := field[sync.Mutex](reflect.ValueOf(client.Client), "startMu")
	starting.Lock()
	defer starting.Unlock()
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if err := client.SessionPing(ctx); err != nil {
		t.Fatalf("session ping: %v", err)
	}
}

func TestCheckRepairsInPlace(t *testing.T) {
	l := newLab(t, 914)
	usePhoneKey(t)
	c := dialEcho(t, mustStart(t, l, "check"))
	echo(t, c, 10*time.Second)
	f := currentForward(t, "check")
	f.forgetAnswer()
	if got := readCheck(t, "check"); !got.Alive || got.Repaired {
		t.Fatalf("healthy tunnel: %+v", got)
	}
	l.link.cut()
	f.forgetAnswer()
	if got := readCheck(t, "check"); !got.Alive || !got.Repaired {
		t.Fatalf("dead relay link: %+v", got)
	}
	echo(t, c, 10*time.Second)
	if got := CheckTunnel("nobody", 1000); got != "" {
		t.Fatalf("no tunnel: %q", got)
	}
}

type tunnelCheck struct {
	Alive    bool
	Ms       int
	Repaired bool
}

func readCheck(t *testing.T, id string) (got tunnelCheck) {
	t.Helper()
	if err := json.Unmarshal([]byte(CheckTunnel(id, 8000)), &got); err != nil {
		t.Fatal(err)
	}
	return got
}

func TestRestartedHelperIsReachedOverTheSameTunnel(t *testing.T) {
	l := newLab(t, 915)
	usePhoneKey(t)
	echo(t, dialEcho(t, mustStart(t, l, "helper")), 10*time.Second)
	before := currentForward(t, "helper")
	l.restartServer()
	time.Sleep(1200 * time.Millisecond)
	echo(t, dialEcho(t, mustStart(t, l, "helper")), 10*time.Second)
	if currentForward(t, "helper") != before {
		t.Fatal("the tunnel was replaced")
	}
}

func TestRestartedHelperNeedsNoNewRelayConnection(t *testing.T) {
	l := newLab(t, 942)
	usePhoneKey(t)
	d, _ := countedTunnel(t, l, "kept")
	l.restartServer()
	time.Sleep(1200 * time.Millisecond)
	echo(t, dialEcho(t, mustStart(t, l, "kept")), 10*time.Second)
	if n := d.relinks.Load(); n != 0 {
		t.Fatalf("the relay connection was made again %d times", n)
	}
}

func TestNextAddressStartsBeforeTheFirstGivesUp(t *testing.T) {
	first, second := newLab(t, 916), newLabOn(t, 917, "localhost")
	usePhoneKey(t)
	first.link.refuse(true)
	start := time.Now()
	d := NewDial("race")
	d.AddAddress(first.address)
	d.AddAddress(second.address)
	d.SetStagger(300)
	port, err := d.Start(labEchoPort)
	if err != nil {
		t.Fatal(err)
	}
	if d.Address() != 1 || d.Reused() {
		t.Fatalf("address %d, reused %v", d.Address(), d.Reused())
	}
	if took := time.Since(start); took > 3*time.Second {
		t.Fatalf("took %v", took)
	}
	echo(t, dialEcho(t, port), 10*time.Second)
	eventually(t, "the losing tunnel is gone", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(forwards["race"]) == 1
	})
}

func TestAddressesOnOneRelayTakeTurns(t *testing.T) {
	first, second := newLab(t, 918), newLab(t, 919)
	usePhoneKey(t)
	first.link.refuse(true)
	d := NewDial("turns")
	d.AddAddress(first.address)
	d.AddAddress(second.address)
	d.SetStagger(50)
	go func() { _, _ = d.Start(labEchoPort) }()
	time.Sleep(time.Second)
	if n := second.link.dialCount(); n != 0 {
		// The computer's own helper uses the relay directly, not this link.
		t.Fatalf("the second address was dialled %d times beside the first", n)
	}
	d.Cancel()
}

func TestCancelEndsTheDialAtOnce(t *testing.T) {
	l := newLab(t, 920)
	usePhoneKey(t)
	l.link.refuse(true)
	d := NewDial("cancel")
	d.AddAddress(l.address)
	ended := make(chan error, 1)
	go func() { _, err := d.Start(labEchoPort); ended <- err }()
	time.Sleep(300 * time.Millisecond)
	start := time.Now()
	d.Cancel()
	if err := <-ended; !errors.Is(err, errCalledOff) {
		t.Fatalf("ended with %v", err)
	}
	if took := time.Since(start); took > 200*time.Millisecond {
		t.Fatalf("took %v", took)
	}
	eventually(t, "the tunnel nobody waits for is stopped", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(forwards["cancel"]) == 0
	})
}

func TestCancelLeavesATunnelAnotherDialWaitsFor(t *testing.T) {
	l := newLab(t, 921)
	usePhoneKey(t)
	l.link.refuse(true)
	d := NewDial("shared")
	d.AddAddress(l.address)
	go func() { _, _ = d.Start(labEchoPort) }()
	other := make(chan error, 1)
	time.Sleep(100 * time.Millisecond)
	go func() { _, err := StartForward("shared", l.address, labEchoPort); other <- err }()
	time.Sleep(200 * time.Millisecond)
	d.Cancel()
	l.link.refuse(false)
	select {
	case err := <-other:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(15 * time.Second):
		t.Fatal("the other dial never ended")
	}
}

func TestTunnelInUseOutlivesTheSwitchToAnotherAddress(t *testing.T) {
	first, second := newLab(t, 922), newLabOn(t, 923, "localhost")
	usePhoneKey(t)
	old := dialEcho(t, mustStart(t, first, "switch"))
	echo(t, old, 10*time.Second)
	leaving := currentForward(t, "switch")
	echo(t, dialEcho(t, mustStart(t, second, "switch")), 10*time.Second)
	echo(t, old, 10*time.Second)
	old.Close()
	select {
	case <-leaving.closed:
	case <-time.After(10 * time.Second):
		t.Fatal("the old tunnel stayed after its last connection ended")
	}
	StopForward("switch")
	mu.Lock()
	defer mu.Unlock()
	if len(forwards["switch"])+len(retired["switch"]) != 0 {
		t.Fatal("tunnels left after StopForward")
	}
}

func TestLateFirstAddressDoesNotTakeOver(t *testing.T) {
	first, second := newLab(t, 924), newLabOn(t, 925, "localhost")
	usePhoneKey(t)
	first.link.refuse(true)
	alone := make(chan error, 1)
	go func() { _, err := StartForward("late", first.address, labEchoPort); alone <- err }()
	time.Sleep(100 * time.Millisecond)
	d := NewDial("late")
	d.AddAddress(first.address)
	d.AddAddress(second.address)
	d.SetStagger(200)
	opened := make(chan error, 1)
	go func() {
		time.Sleep(50 * time.Millisecond)
		_, err := OpenPort("late", labEchoPort)
		opened <- err
	}()
	port, err := d.Start(labEchoPort)
	if err != nil {
		t.Fatal(err)
	}
	c := dialEcho(t, port)
	echo(t, c, 10*time.Second)
	select {
	case err := <-opened:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("OpenPort waits for the address that does not answer")
	}
	inUse := currentForward(t, "late")
	first.link.refuse(false)
	select {
	case err := <-alone:
		if !errors.Is(err, errOvertaken) {
			t.Fatalf("the first address ended with %v", err)
		}
	case <-time.After(25 * time.Second):
		t.Fatal("the first address never ended")
	}
	if currentForward(t, "late") != inUse {
		t.Fatal("the late address took over")
	}
	echo(t, c, 10*time.Second)
}

func TestStopEndsDialsThatHaveNotEnded(t *testing.T) {
	l := newLab(t, 926)
	usePhoneKey(t)
	waiting := NewDial("stop")
	waiting.AddAddress(l.address)
	StopForward("stop")
	if _, err := waiting.Start(labEchoPort); !errors.Is(err, errCalledOff) {
		t.Fatalf("a dial started after the stop ended with %v", err)
	}
	mustStart(t, l, "stop")
	f := currentForward(t, "stop")
	// The next dial finds the tunnel silent and is checking it when the stop comes.
	l.link.cut()
	l.link.refuse(true)
	f.forgetAnswer()
	checking := make(chan error, 1)
	go func() { _, err := StartForward("stop", l.address, labEchoPort); checking <- err }()
	time.Sleep(200 * time.Millisecond)
	StopForward("stop")
	if err := <-checking; err == nil {
		t.Fatal("the dial went on after the stop")
	}
	time.Sleep(300 * time.Millisecond)
	mu.Lock()
	defer mu.Unlock()
	if len(forwards["stop"])+len(dials["stop"]) != 0 {
		t.Fatal("something was left after StopForward")
	}
}

func TestSilentRelayGetsNoHeadStart(t *testing.T) {
	first, second := newLab(t, 929), newLabOn(t, 930, "localhost")
	usePhoneKey(t)
	first.link.refuse(true)
	dial := func() time.Duration {
		t.Helper()
		start := time.Now()
		d := NewDial("silent")
		d.AddAddress(first.address)
		d.AddAddress(second.address)
		d.SetStagger(2000)
		if _, err := d.Start(labEchoPort); err != nil {
			t.Fatal(err)
		}
		if d.Address() != 1 {
			t.Fatalf("address %d answered", d.Address())
		}
		StopForward("silent")
		return time.Since(start)
	}
	if took := dial(); took < 2*time.Second {
		t.Fatalf("the preferred relay had no head start: %v", took)
	}
	if took := dial(); took >= 2*time.Second {
		t.Fatalf("the relay that stayed silent had its head start again: %v", took)
	}
	NetworkChanged(true)
	if relaySilentLately(first.address) {
		t.Fatal("still held against the relay on another network")
	}
	// It answers again, and its head start is back.
	first.link.refuse(false)
	d := NewDial("silent")
	d.AddAddress(first.address)
	d.AddAddress(second.address)
	d.SetStagger(5000)
	if _, err := d.Start(labEchoPort); err != nil {
		t.Fatal(err)
	}
	if d.Address() != 0 {
		t.Fatal("the preferred relay is not used although it answers")
	}
}

func TestSessionBeginsWithTheHello(t *testing.T) {
	l := newLab(t, 931)
	usePhoneKey(t)
	// The computer learns this phone's key; from then on it answers the session's first packet at once.
	mustStart(t, l, "session")
	StopForward("session")
	port := mustStart(t, l, "session")
	if !currentForward(t, "session").client.SessionSince(time.Time{}) {
		t.Fatal("the hello was answered and the session has not begun")
	}
	echo(t, dialEcho(t, port), 10*time.Second)
}

// hastyTunnel asks for two sessions at once when it is told to, as a relay link that stalled delivers them.
type hastyTunnel struct {
	tunnel
	hasty atomic.Bool
	asked atomic.Int32
}

func (h *hastyTunnel) RenewSession() {
	h.asked.Add(1)
	if h.hasty.Swap(false) {
		h.tunnel.RenewSession()
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Millisecond)
		defer cancel()
		_ = h.tunnel.SessionPing(ctx)
	}
	h.tunnel.RenewSession()
}

func TestLostSessionRequestIsRepeatedSoon(t *testing.T) {
	var h *hastyTunnel
	before := newTunnel
	newTunnel = func(id, token string, k key.NodePrivate) tunnel {
		h = &hastyTunnel{tunnel: before(id, token, k)}
		return h
	}
	t.Cleanup(func() { newTunnel = before })
	l := newLab(t, 933)
	usePhoneKey(t)
	c := dialEcho(t, mustStart(t, l, "hasty"))
	defer c.Close()
	echo(t, c, 10*time.Second)
	f := currentForward(t, "hasty")
	time.Sleep(50 * time.Millisecond)
	h.asked.Store(0)
	h.hasty.Store(true)
	start := time.Now()
	f.renewSession()
	echo(t, c, 10*time.Second)
	// WireGuard alone asks again after 5 s.
	if took := time.Since(start); took > 3*time.Second {
		t.Fatalf("took %v", took)
	}
	t.Logf("a session after %v, asked for %d times", elapsed(start), h.asked.Load())
}

func TestPacketsStaySmall(t *testing.T) {
	l := newLab(t, 932)
	usePhoneKey(t)
	port := mustStart(t, l, "small")
	var largest [2]atomic.Int64
	for side, end := range []any{currentForward(t, "small").client.(clientTunnel).Client, l.server} {
		sys := systemOf(reflect.ValueOf(end))
		if sys == nil {
			t.Fatalf("no running parts in %T", end)
		}
		sys.Tun.Get().SetConnectionCounter(func(_ ipproto.Proto, _, _ netip.AddrPort, packets, bytes int, _ bool) {
			for size := int64(bytes / packets); ; {
				before := largest[side].Load()
				if size <= before || largest[side].CompareAndSwap(before, size) {
					return
				}
			}
		})
	}
	c := dialEcho(t, port)
	defer c.Close()
	sent := make([]byte, 200_000)
	go func() { _, _ = c.Write(sent) }()
	_ = c.SetReadDeadline(time.Now().Add(20 * time.Second))
	if _, err := io.ReadFull(c, make([]byte, len(sent))); err != nil {
		t.Fatal(err)
	}
	for side, who := range []string{"phone", "computer"} {
		size := largest[side].Load()
		t.Logf("largest packet of the %s: %d", who, size)
		if size > innerPacket {
			t.Errorf("the %s sent a packet of %d bytes, more than %d", who, size, innerPacket)
		}
		if size < innerPacket-100 {
			t.Errorf("the %s filled only %d bytes of a packet", who, size)
		}
	}
}

func TestConnectionThatStaysKeepsItsTunnel(t *testing.T) {
	first, second := newLab(t, 927), newLabOn(t, 928, "localhost")
	usePhoneKey(t)
	old := dialEcho(t, mustStart(t, first, "kept"))
	echo(t, old, 10*time.Second)
	stays := currentForward(t, "kept")
	beside := dialEcho(t, mustStart(t, second, "kept"))
	echo(t, beside, 10*time.Second)
	goes := currentForward(t, "kept")
	if goes == stays {
		t.Fatal("the dial did not use the other address")
	}
	mu.Lock()
	leaving := len(retired["kept"])
	mu.Unlock()
	if leaving != 0 {
		t.Fatal("the tunnel of the old connection is on its way out while that is open")
	}
	// The old connection answered after all, so the new one is ended.
	beside.Close()
	select {
	case <-goes.closed:
	case <-time.After(10 * time.Second):
		t.Fatal("the tunnel of the dial stayed")
	}
	if currentForward(t, "kept") != stays {
		t.Fatal("the machine does not use the tunnel of the connection that stayed")
	}
	echo(t, old, 10*time.Second)
}

func TestLateLaneLeavesTheTunnelOfAConnection(t *testing.T) {
	first, second := newLab(t, 929), newLabOn(t, 930, "localhost")
	usePhoneKey(t)
	old := dialEcho(t, mustStart(t, first, "lane"))
	defer old.Close()
	echo(t, old, 10*time.Second)
	carrying := currentForward(t, "lane")
	echo(t, dialEcho(t, mustStart(t, second, "lane")), 10*time.Second)
	// The dial asked the old address too, and its answer came right behind the winner's.
	late := make(chan lane, 1)
	late <- lane{f: carrying, reused: true}
	dropLate("lane", late, 1)
	mu.Lock()
	leaving := len(retired["lane"])
	mu.Unlock()
	if leaving != 0 {
		t.Fatal("the tunnel of an open connection is on its way out")
	}
	echo(t, old, 10*time.Second)
}

// deafTunnel is a tunnel whose pings get no answer while it is deaf, as behind a full slow link.
type deafTunnel struct {
	tunnel
	deaf    atomic.Bool
	relinks atomic.Int32
}

func (d *deafTunnel) unanswered(ctx context.Context) error {
	if !d.deaf.Load() {
		return nil
	}
	<-ctx.Done()
	return ctx.Err()
}

func (d *deafTunnel) Ping(ctx context.Context) (tailcat.PingResult, error) {
	if err := d.unanswered(ctx); err != nil {
		return tailcat.PingResult{}, err
	}
	return d.tunnel.Ping(ctx)
}

func (d *deafTunnel) DiscoPing(ctx context.Context) (*ipnstate.PingResult, error) {
	if err := d.unanswered(ctx); err != nil {
		return nil, err
	}
	return d.tunnel.DiscoPing(ctx)
}

func (d *deafTunnel) SessionPing(ctx context.Context) error {
	if err := d.unanswered(ctx); err != nil {
		return err
	}
	return d.tunnel.SessionPing(ctx)
}

func (d *deafTunnel) Relink() bool {
	d.relinks.Add(1)
	return d.tunnel.Relink()
}

func TestTunnelThatStillBringsDataIsNotDead(t *testing.T) {
	var d *deafTunnel
	before := newTunnel
	newTunnel = func(id, token string, k key.NodePrivate) tunnel {
		d = &deafTunnel{tunnel: before(id, token, k)}
		return d
	}
	t.Cleanup(func() { newTunnel = before })
	l := newLab(t, 931)
	usePhoneKey(t)
	c := dialEcho(t, mustStart(t, l, "slow"))
	defer c.Close()
	echo(t, c, 10*time.Second)
	f := currentForward(t, "slow")

	d.deaf.Store(true)
	loading, loaded := make(chan struct{}), make(chan error, 1)
	go func() {
		for {
			select {
			case <-loading:
				loaded <- nil
				return
			case <-time.After(50 * time.Millisecond):
			}
			_ = c.SetDeadline(time.Now().Add(10 * time.Second))
			if _, err := c.Write([]byte{'x'}); err != nil {
				loaded <- err
				return
			}
			if _, err := io.ReadFull(c, make([]byte, 1)); err != nil {
				loaded <- err
				return
			}
		}
	}()
	f.forgetAnswer()
	mustStart(t, l, "slow")
	if n := d.relinks.Load(); n != 0 || currentForward(t, "slow") != f {
		t.Fatalf("the tunnel was repaired %d times or replaced under a running answer", n)
	}
	close(loading)
	if err := <-loaded; err != nil {
		t.Fatalf("the answer was lost: %v", err)
	}

	// Without data the same silence is a dead tunnel.
	time.Sleep(200 * time.Millisecond)
	f.forgetAnswer()
	if got := readCheck(t, "slow"); got.Alive || d.relinks.Load() == 0 {
		t.Fatalf("a silent tunnel counts as alive: %+v after %d repairs", got, d.relinks.Load())
	}
}

// lateRelay is a tunnel whose relay connection only comes back while a check runs, and the computer's answer later still.
type lateRelay struct {
	deafTunnel
	heard atomic.Pointer[time.Time]
}

func (r *lateRelay) RelayHeard() time.Time {
	if heard := r.heard.Load(); heard != nil {
		return *heard
	}
	return time.Time{}
}

func TestRelayThatJustCameBackIsNotDroppedAgain(t *testing.T) {
	var r *lateRelay
	before := newTunnel
	newTunnel = func(id, token string, k key.NodePrivate) tunnel {
		r = &lateRelay{deafTunnel: deafTunnel{tunnel: before(id, token, k)}}
		return r
	}
	t.Cleanup(func() { newTunnel = before })
	l := newLab(t, 937)
	usePhoneKey(t)
	c := dialEcho(t, mustStart(t, l, "late"))
	defer c.Close()
	echo(t, c, 10*time.Second)
	f := currentForward(t, "late")
	keepRelayAway(t, true)
	limit := f.repairWait()
	f.forgetAnswer()
	f.relinkedAt = time.Now().Add(-5 * time.Second)
	r.deaf.Store(true)
	time.AfterFunc(limit*8/10, func() { now := time.Now(); r.heard.Store(&now) })
	time.AfterFunc(limit*12/10, func() { r.deaf.Store(false) })
	if got := readCheck(t, "late"); !got.Alive {
		t.Fatalf("the tunnel counts as dead: %+v", got)
	}
	if n := r.relinks.Load(); n != 0 {
		t.Fatalf("the relay connection that had just come back was made again %d times", n)
	}
}

// keepRelayAway keeps every relay out of reach of the knocks until the test calls the function it returns; lost says what
// the knocks report then.
func keepRelayAway(t *testing.T, lost bool) (back func()) {
	t.Helper()
	before, reached := knockRelay, make(chan struct{})
	knockRelay = func(ctx context.Context, _ []string, _ *relayGap, knocks chan<- knocked) {
		k := knocked{lost: lost}
		select {
		case <-reached:
			k = knocked{}
		default:
		}
		select {
		case <-ctx.Done():
		case <-reached:
			knocks <- k
		}
	}
	t.Cleanup(func() { StopAll(); knockRelay = before })
	return sync.OnceFunc(func() { close(reached) })
}

// countedTunnel starts machine id's tunnel with an open connection through it, and counts its repairs.
func countedTunnel(t *testing.T, l *lab, id string) (*deafTunnel, *forward) {
	t.Helper()
	var d *deafTunnel
	before := newTunnel
	newTunnel = func(id, token string, k key.NodePrivate) tunnel {
		d = &deafTunnel{tunnel: before(id, token, k)}
		return d
	}
	t.Cleanup(func() { newTunnel = before })
	c := dialEcho(t, mustStart(t, l, id))
	t.Cleanup(func() { c.Close() })
	echo(t, c, 10*time.Second)
	f := currentForward(t, id)
	for end := time.Now().Add(5 * time.Second); !f.relayMet.Load(); time.Sleep(time.Millisecond) {
		if time.Now().After(end) {
			t.Fatal("no knock got through to the relay")
		}
	}
	f.forgetAnswer()
	return d, f
}

func TestStalledRelayConnectionIsKept(t *testing.T) {
	l := newLab(t, 938)
	usePhoneKey(t)
	d, f := countedTunnel(t, l, "stall")
	back := keepRelayAway(t, false)
	l.link.hold(true)
	time.AfterFunc(f.checkLimit()+500*time.Millisecond, func() { l.link.hold(false); back() })
	if got := readCheck(t, "stall"); !got.Alive || got.Repaired || d.relinks.Load() != 0 {
		t.Fatalf("after a stall: %+v, %d repairs", got, d.relinks.Load())
	}
}

func TestRelayConnectionIsKeptWhileOnlyTheRelayStalls(t *testing.T) {
	l := newLab(t, 944)
	usePhoneKey(t)
	d, f := countedTunnel(t, l, "busy")
	l.link.hold(true)
	// Long enough for a second check: one waits for its own limit and two repairs.
	lasts := f.checkLimit() + 2*f.repairWait() + time.Second
	time.AfterFunc(lasts, func() { l.link.hold(false) })
	start := time.Now()
	if _, err := f.check(f.ctx, false, 1); !errors.Is(err, errSilent) {
		t.Fatalf("the first check ended with %v", err)
	}
	if _, err := f.check(f.ctx, false, 1); err != nil {
		t.Fatalf("the second check: %v", err)
	}
	if took, n := time.Since(start), d.relinks.Load(); n != 0 || took > lasts+500*time.Millisecond {
		t.Fatalf("%d repairs, answered %v after a stall of %v began", n, took, lasts)
	}
}

func TestUnwatchedGapLeavesTheLibraryTrying(t *testing.T) {
	l := newLab(t, 948)
	usePhoneKey(t)
	d, f := countedTunnel(t, l, "left")
	keepRelayAway(t, true)
	l.link.cut()
	began := time.Now()
	if _, err := f.check(f.ctx, false, 1); !errors.Is(err, errSilent) || d.relinks.Load() != 0 {
		t.Fatalf("the check ended with %v after %d repairs", err, d.relinks.Load())
	}
	for end := time.Now().Add(gapUnwatched + 3*time.Second); d.relinks.Load() == 0 || !d.RelayHeard().After(began); time.Sleep(10 * time.Millisecond) {
		if time.Now().After(end) {
			t.Fatalf("still dead after %d repairs", d.relinks.Load())
		}
	}
}

func TestLinksAreMadeAgainWhereNoKnockEverGotThrough(t *testing.T) {
	l := newLab(t, 947)
	usePhoneKey(t)
	d, f := countedTunnel(t, l, "unmet")
	keepRelayAway(t, true)
	f.relayMet.Store(false)
	l.link.cut()
	if got := readCheck(t, "unmet"); !got.Alive || d.relinks.Load() != 1 {
		t.Fatalf("%+v after %d repairs", got, d.relinks.Load())
	}
}

func TestDialGoesOutWithTheRepairNotAfterIt(t *testing.T) {
	l := newLab(t, 946)
	usePhoneKey(t)
	d, f := countedTunnel(t, l, "beside")
	// No check ever gets its answer, so only a dial that does not wait for one comes through.
	d.deaf.Store(true)
	l.link.cut()
	ctx, cancel := context.WithTimeout(context.Background(), 8*time.Second)
	defer cancel()
	conn, err := f.dial(ctx, labEchoPort)
	if err != nil {
		t.Fatalf("%v after %d repairs", err, d.relinks.Load())
	}
	defer conn.Close()
	echo(t, conn, 5*time.Second)
	if n := d.relinks.Load(); n != 1 {
		t.Fatalf("%d repairs", n)
	}
}

func TestGreetTellsWhetherTheRelaySpeaks(t *testing.T) {
	l := newLab(t, 945)
	relay := relayAddresses(l.address)[0]
	for _, silent := range []bool{false, true} {
		l.link.hold(silent)
		conn, err := net.Dial("tcp", relay)
		if err != nil {
			t.Fatal(err)
		}
		ctx, cancel := context.WithTimeout(context.Background(), 500*time.Millisecond)
		if got := greet(ctx, conn, relay); got == silent {
			t.Errorf("silent %v: greeted %v", silent, got)
		}
		cancel()
		conn.Close()
	}
	l.link.hold(false)
}

func TestKnockCutShortSaysNothingAboutTheRelay(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	dial := func(context.Context, string) (net.Conn, error) {
		phone, _ := net.Pipe()
		return phone, nil
	}
	greet := func(ctx context.Context, _ net.Conn, _ string) bool {
		cancel()
		<-ctx.Done()
		return false
	}
	gap := &relayGap{since: time.Now()}
	knock(ctx, []string{"relay"}, gap, make(chan knocked, 1), dial, greet)
	if gap.silent.Load() {
		t.Fatal("the relay counts as silent")
	}
}

func TestDeadRelayConnectionIsMadeAgainOnceTheRelayIsBack(t *testing.T) {
	l := newLab(t, 939)
	usePhoneKey(t)
	d, f := countedTunnel(t, l, "gone")
	back := keepRelayAway(t, true)
	l.link.cut()
	checked := make(chan tunnelCheck, 1)
	go func() { checked <- readCheck(t, "gone") }()
	time.Sleep(f.checkLimit() + 500*time.Millisecond)
	if n := d.relinks.Load(); n != 0 {
		t.Fatalf("repaired %d times without a relay", n)
	}
	start := time.Now()
	back()
	got := <-checked
	if took := time.Since(start); !got.Alive || d.relinks.Load() != 1 || took > time.Second {
		t.Fatalf("%+v after %v and %d repairs", got, took, d.relinks.Load())
	}
}

func TestRepairIsMadeAgainOnceTheRelayIsBack(t *testing.T) {
	l := newLab(t, 940)
	usePhoneKey(t)
	d, f := countedTunnel(t, l, "again")
	back := keepRelayAway(t, true)
	l.link.hold(true)
	checked := make(chan error, 1)
	go func() {
		_, err := f.check(f.ctx, true, 1)
		checked <- err
	}()
	time.Sleep(500 * time.Millisecond)
	if n := d.relinks.Load(); n != 1 {
		t.Fatalf("repaired %d times", n)
	}
	// The repair's own connection never gets through, as after a lost packet.
	l.link.cut()
	l.link.hold(false)
	start := time.Now()
	back()
	err := <-checked
	if took := time.Since(start); err != nil || d.relinks.Load() != 2 || took > time.Second {
		t.Fatalf("%v after %v and %d repairs", err, took, d.relinks.Load())
	}
}

func TestKnockTellsAStallFromALoss(t *testing.T) {
	const trip, gap = 150 * time.Millisecond, 1500 * time.Millisecond
	for _, c := range []struct {
		name string
		gap  time.Duration
		held bool
		want knocked
	}{
		{"always there", 0, false, knocked{}},
		{"a loss", gap, false, knocked{lost: true}},
		{"a stall", gap, true, knocked{held: true}},
		{"only the relay stalls", gap, true, knocked{held: true}},
	} {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			back := time.Now().Add(c.gap)
			relayOnly := strings.HasPrefix(c.name, "only")
			waits := func(ctx context.Context, stalls bool) error {
				ctx, cancel := context.WithTimeout(ctx, knockWait)
				defer cancel()
				answer := time.After(trip)
				if gone := time.Until(back); gone > 0 && stalls {
					answer = nil
					if c.held {
						answer = time.After(gone + trip)
					}
				}
				select {
				case <-answer:
					return nil
				case <-ctx.Done():
					return ctx.Err()
				}
			}
			dial := func(ctx context.Context, address string) (net.Conn, error) {
				if address == "unreachable" {
					return nil, errors.New("no route")
				}
				if err := waits(ctx, !relayOnly); err != nil {
					return nil, err
				}
				conn, _ := net.Pipe()
				return conn, nil
			}
			greet := func(ctx context.Context, _ net.Conn, _ string) bool { return waits(ctx, true) == nil }
			ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
			defer cancel()
			knocks := make(chan knocked, 1)
			gap := &relayGap{since: time.Now()}
			gap.usual.Store(int64(trip))
			knock(ctx, []string{"relay", "unreachable"}, gap, knocks, dial, greet)
			select {
			case got := <-knocks:
				if got.sent.IsZero() {
					t.Fatal("it does not say when it was sent")
				}
				got.sent = time.Time{}
				if got != c.want {
					t.Fatalf("%+v instead of %+v", got, c.want)
				}
			default:
				t.Fatal("it gave up")
			}
			if took := time.Since(back); took > 2*trip+2*knockEvery+knockLook+100*time.Millisecond {
				t.Fatalf("noticed %v after the relay was back", took)
			}
		})
	}
}

func TestAnswerAfterAGapIsNoRoundTrip(t *testing.T) {
	f := &forward{}
	for _, step := range []struct{ took, want time.Duration }{
		{time.Second, time.Second},
		{200 * time.Millisecond, 200 * time.Millisecond},
		{6 * time.Second, 400 * time.Millisecond},
		{500 * time.Millisecond, 500 * time.Millisecond},
	} {
		f.noteRoundTrip(step.took)
		if got := f.roundTrip(); got != step.want {
			t.Fatalf("after an answer that took %v the round trip is %v", step.took, got)
		}
		if !f.justAnswered() {
			t.Fatal("the answer does not count")
		}
	}
}

func TestRelayAddressesAreTheKnownNumbers(t *testing.T) {
	l := newLab(t, 941)
	info, err := tailcat.ParseAddr(tailcat.Addr(l.address))
	if err != nil {
		t.Fatal(err)
	}
	node := info.Region[0].Nodes[0]
	want := net.JoinHostPort("127.0.0.1", strconv.Itoa(node.DERPPort))
	if got := relayAddresses(l.address); len(got) != 1 || got[0] != want {
		t.Fatalf("%v instead of %s", got, want)
	}
	node.IPv4, node.IPv6, node.HostName = "", "", "relay.example"
	named := string(info.Addr())
	if got := relayAddresses(named); len(got) != 1 || got[0] != net.JoinHostPort("relay.example", strconv.Itoa(node.DERPPort)) {
		t.Fatalf("by name: %v", got)
	}
	keepRelay("relay.example", relayIPs{V4: "192.0.2.7"})
	t.Cleanup(func() { keepRelay("relay.example", relayIPs{}) })
	if got := relayAddresses(named); len(got) != 1 || got[0] != net.JoinHostPort("192.0.2.7", strconv.Itoa(node.DERPPort)) {
		t.Fatalf("with its last number: %v", got)
	}
}

func TestSilenceEndsNoConnection(t *testing.T) {
	l := newLab(t, 936)
	usePhoneKey(t)
	c := dialEcho(t, mustStart(t, l, "silence"))
	defer c.Close()
	echo(t, c, 10*time.Second)
	f := currentForward(t, "silence")
	l.link.hold(true)
	t.Cleanup(func() { l.link.hold(false) })

	// Longer than one check with its repair.
	f.forgetAnswer()
	short := NewDial("silence")
	short.AddAddress(l.address)
	short.patience = 5 * time.Second
	start := time.Now()
	if _, err := short.Start(labEchoPort); !errors.Is(err, errSilent) {
		t.Fatalf("a dial into silence ended with %v", err)
	}
	if took := time.Since(start); took < short.patience || took > short.patience+time.Second {
		t.Fatalf("it ended after %v", took)
	}

	beside := make(chan error, 1)
	go func() {
		_, err := StartForward("silence", l.address, labEchoPort)
		beside <- err
	}()
	time.Sleep(4 * time.Second)
	l.link.hold(false)
	back := time.Now()
	echo(t, c, 10*time.Second)
	t.Logf("the open connection answered %v after the network was back", elapsed(back))
	if err := <-beside; err != nil {
		t.Fatalf("the dial beside it: %v", err)
	}
	t.Logf("the dial beside it got through %v after the network was back", elapsed(back))
	if currentForward(t, "silence") != f {
		t.Fatal("the tunnel was replaced")
	}
}

// lostSession is a tunnel whose path answers while its session is lost for good.
type lostSession struct {
	tunnel
	lost atomic.Bool
}

func (s *lostSession) SessionPing(ctx context.Context) error {
	if !s.lost.Load() {
		return s.tunnel.SessionPing(ctx)
	}
	<-ctx.Done()
	return ctx.Err()
}

func (s *lostSession) RenewSession() {
	if !s.lost.Load() {
		s.tunnel.RenewSession()
	}
}

func TestLostSessionGetsANewTunnel(t *testing.T) {
	var first *lostSession
	before := newTunnel
	newTunnel = func(id, token string, k key.NodePrivate) tunnel {
		s := &lostSession{tunnel: before(id, token, k)}
		if first == nil {
			first = s
		}
		return s
	}
	t.Cleanup(func() { newTunnel = before })
	l := newLab(t, 937)
	usePhoneKey(t)
	c := dialEcho(t, mustStart(t, l, "lost"))
	defer c.Close()
	echo(t, c, 10*time.Second)
	f := currentForward(t, "lost")
	first.lost.Store(true)
	time.Sleep(200 * time.Millisecond)
	f.forgetAnswer()
	start := time.Now()
	echo(t, dialEcho(t, mustStart(t, l, "lost")), 10*time.Second)
	if took := time.Since(start); took > 10*time.Second {
		t.Fatalf("took %v", took)
	}
	if currentForward(t, "lost") == f {
		t.Fatal("the tunnel with the lost session stayed")
	}
}

func TestKnownRelayGoesBeforeItsHostname(t *testing.T) {
	address := addressOn("relay.test", 0)
	keepRelay("relay.test", relayIPs{})
	if withKnownRelay(address) != address {
		t.Fatal("an unknown relay changed the address")
	}
	relayFile := filepath.Join(t.TempDir(), "relays.json")
	useRelayFile(relayFile)
	lookupBefore := lookupRelay
	lookupRelay = func(context.Context, string) ([]netip.Addr, error) {
		return []netip.Addr{netip.MustParseAddr("192.0.2.7"), netip.MustParseAddr("2001:db8::7")}, nil
	}
	t.Cleanup(func() {
		lookupRelay = lookupBefore
		keepRelay("relay.test", relayIPs{})
		relays.Lock()
		relays.file = ""
		relays.Unlock()
	})
	rememberRelay(address)
	relays.Lock()
	delete(relays.known, "relay.test")
	relays.Unlock()
	useRelayFile(relayFile)
	info, err := tailcat.ParseAddr(tailcat.Addr(withKnownRelay(address)))
	if err != nil {
		t.Fatal(err)
	}
	nodes := info.Region[0].Nodes
	if len(nodes) != 2 || nodes[0].IPv4 != "192.0.2.7" || nodes[0].IPv6 != "2001:db8::7" || nodes[0].HostName != "relay.test" {
		t.Fatalf("nodes: %+v", nodes)
	}
	if nodes[1].IPv4 != "" || nodes[1].HostName != "relay.test" {
		t.Fatalf("the hostname is not the fallback: %+v", nodes[1])
	}
	// An address that brings its relay's IPs, or a public region, stays as it is.
	withIPs := tailcat.NewPrivateKey()
	withIPs.Public.Region = []*tailcfg.DERPRegion{{Nodes: []*tailcfg.DERPNode{{HostName: "relay.test", IPv4: "192.0.2.9"}}}}
	for _, unchanged := range []string{string(withIPs.Public.Addr()), addressOn("", 903), "tcbroken"} {
		if withKnownRelay(unchanged) != unchanged {
			t.Fatal("an address without a hostname to look up changed")
		}
	}
	forgetRelay(address)
	if withKnownRelay(address) != address {
		t.Fatal("a forgotten relay is still used")
	}
}

func eventually(t *testing.T, what string, ok func() bool) {
	t.Helper()
	for end := time.Now().Add(5 * time.Second); time.Now().Before(end); time.Sleep(20 * time.Millisecond) {
		if ok() {
			return
		}
	}
	t.Fatal(what + ": not after 5 s")
}
