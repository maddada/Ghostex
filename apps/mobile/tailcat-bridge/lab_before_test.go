package tailcatbridge

import (
	"expvar"
	"fmt"
	"io"
	"net"
	"os"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

// Times that mean the same on the bridge of 15.1 and on this one; run each on both to compare.

// labFirst is how long the first answer through a new tunnel may take, also at 600 ms a hop.
const labFirst = 30 * time.Second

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
		echo(t, c, labFirst)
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
	echo(t, dialEcho(t, port), labFirst)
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
	echo(t, dialEcho(t, port), labFirst)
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

// An SSH connection is open, nothing comes from the computer for a while, and the app dials beside it after a second:
// how long after the network is back until either of the two connections answers.
//
// The library tries the relay every 1.5 s, so a silence of one exact length always ends at the same point between two
// tries. LAB_SHIFT=<ms> makes every silence that much longer; runs with different ones show all points.
func TestLabSilence(t *testing.T) {
	usePhoneKey(t)
	shift, _ := time.ParseDuration(os.Getenv("LAB_SHIFT") + "ms")
	lengths := []int{3, 5, 8, 10, 12, 14, 17, 20}
	// LAB_LENGTHS="5 12 20" measures those alone.
	if only := strings.Fields(os.Getenv("LAB_LENGTHS")); len(only) > 0 {
		lengths = nil
		for _, one := range only {
			seconds, err := strconv.Atoi(one)
			if err != nil {
				t.Fatal(err)
			}
			lengths = append(lengths, seconds)
		}
	}
	// LAB_STALLS=<seconds> stalls the whole network instead, for a single length.
	stalls, _ := strconv.Atoi(os.Getenv("LAB_STALLS"))
	if stalls > 0 {
		lengths = []int{stalls}
	}
	rtt := loopbackRTT(t)
	var all sync.WaitGroup
	for i, seconds := range lengths {
		l, id, lasts := newLab(t, int64(940+i)), fmt.Sprintf("silence%d", i), time.Duration(seconds)*time.Second+shift
		c := dialEcho(t, mustStart(t, l, id))
		echo(t, c, labFirst)
		all.Add(1)
		go func() {
			defer all.Done()
			back := time.Now().Add(lasts)
			if stalls > 0 {
				go stallNetwork(lasts)
			} else {
				l.link.hold(true)
				time.AfterFunc(lasts, func() { l.link.hold(false) })
			}
			works := make(chan string, 2)
			ask := func(c net.Conn, who string) {
				_ = c.SetDeadline(back.Add(20 * time.Second))
				if _, err := c.Write([]byte{'x'}); err != nil {
					return
				}
				if _, err := c.Read(make([]byte, 1)); err == nil {
					works <- who
				}
			}
			go ask(c, "the open one")
			go func() {
				time.Sleep(time.Second)
				port, err := StartForward(id, l.address, labEchoPort)
				if err != nil {
					return
				}
				if c, err := net.Dial("tcp", net.JoinHostPort("127.0.0.1", itoa(port))); err == nil {
					ask(c, "a new one")
				}
			}()
			select {
			case who := <-works:
				report(t, fmt.Sprintf("%d s of silence: %s", seconds, who), time.Since(back), rtt)
			case <-time.After(lasts + 21*time.Second):
				t.Logf("MEASURE %d s of silence: no answer in 20 s", seconds)
			}
		}()
	}
	all.Wait()
	var dropped strings.Builder
	if counts, ok := expvar.Get("derp_packets_dropped").(interface{ WritePrometheus(io.Writer, string) }); ok {
		counts.WritePrometheus(&dropped, "")
	}
	for _, line := range strings.Split(dropped.String(), "\n") {
		if line != "" && !strings.HasPrefix(line, "#") && !strings.HasSuffix(line, " 0") {
			t.Logf("COUNT dropped by the relays: %s", line)
		}
	}
}
