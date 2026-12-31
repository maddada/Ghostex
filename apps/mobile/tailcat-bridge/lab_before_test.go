package tailcatbridge

import (
	"net"
	"testing"
	"time"
)

// Times that mean the same on the bridge of 15.1 and on this one; run each on both to compare.

func report(t *testing.T, what string, d, rtt time.Duration) {
	t.Helper()
	t.Logf("MEASURE %-34s %7.0f ms  %5.1f round trips", what, float64(d.Microseconds())/1000, float64(d)/float64(rtt))
}

func TestLabColdStart(t *testing.T) {
	l := newLab(t, 901)
	usePhoneKey(t)
	rtt := loopbackRTT(t)
	time.Sleep(time.Second) // the computer's own relay connection is up long before a phone dials
	for i := range 3 {
		start := time.Now()
		port := mustStart(t, l, "cold")
		ready := time.Since(start)
		c := dialEcho(t, port)
		echo(t, c, 10*time.Second)
		report(t, "cold: tunnel ready", ready, rtt)
		report(t, "cold: first byte answered", time.Since(start), rtt)
		c.Close()
		if i < 2 {
			StopForward("cold")
			time.Sleep(200 * time.Millisecond)
		}
	}
}

func TestLabRedialOnDeadRelayLink(t *testing.T) {
	l := newLab(t, 902)
	usePhoneKey(t)
	rtt := loopbackRTT(t)
	time.Sleep(time.Second)
	port := mustStart(t, l, "redial")
	echo(t, dialEcho(t, port), 10*time.Second)
	for range 3 {
		l.link.cut()
		start := time.Now()
		c := dialEcho(t, mustStart(t, l, "redial"))
		echo(t, c, 20*time.Second)
		report(t, "dead relay link: redial answered", time.Since(start), rtt)
		c.Close()
	}
}

func TestLabRedialAfterHelperRestart(t *testing.T) {
	l := newLab(t, 903)
	usePhoneKey(t)
	rtt := loopbackRTT(t)
	time.Sleep(time.Second)
	port := mustStart(t, l, "restart")
	echo(t, dialEcho(t, port), 10*time.Second)
	for range 2 {
		l.restartServer()
		time.Sleep(time.Second)
		start := time.Now()
		c := dialEcho(t, mustStart(t, l, "restart"))
		echo(t, c, 20*time.Second)
		report(t, "helper restarted: redial answered", time.Since(start), rtt)
		c.Close()
	}
}

// An open connection through the tunnel while its relay link dies: how long until a byte comes back on it, when
// nobody redials. Android's network monitor polls every 10 minutes, so this is what an open chat sees there.
func TestLabOpenStreamOverDeadRelayLink(t *testing.T) {
	l := newLab(t, 904)
	usePhoneKey(t)
	rtt := loopbackRTT(t)
	time.Sleep(time.Second)
	c := dialEcho(t, mustStart(t, l, "stream"))
	echo(t, c, 10*time.Second)
	l.link.cut()
	start := time.Now()
	labNetworkChanged()
	_ = c.SetDeadline(start.Add(25 * time.Second))
	if _, err := c.Write([]byte{'x'}); err != nil {
		t.Fatal(err)
	}
	if _, err := c.Read(make([]byte, 1)); err != nil {
		if ne, ok := err.(net.Error); ok && ne.Timeout() {
			t.Logf("MEASURE %-34s no answer in 25 s", "dead relay link: open stream")
			return
		}
		t.Fatal(err)
	}
	report(t, "dead relay link: open stream", time.Since(start), rtt)
}
