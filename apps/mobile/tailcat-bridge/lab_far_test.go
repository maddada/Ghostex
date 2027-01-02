package tailcatbridge

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"os/exec"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

// What a slow line and a long time without network do to a tunnel. Each measures in a network of its own, see lab_test.go.

// logCount counts lines of the bridge's log and still writes them.
type logCount struct {
	mu   sync.Mutex
	seen map[string]int
}

const (
	madeAgain   = "(debug-break-derp)"
	checkFailed = "tunnel check failed"
	rebuilt     = "rebuilding the tunnel"
	newSession  = "the session does not; starting"
)

func countLog(t *testing.T) *logCount {
	t.Helper()
	c := &logCount{seen: map[string]int{}}
	log.SetOutput(c)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })
	return c
}

func (c *logCount) Write(line []byte) (int, error) {
	c.mu.Lock()
	for _, what := range []string{madeAgain, checkFailed, rebuilt, newSession} {
		c.seen[what] += bytes.Count(line, []byte(what))
	}
	c.mu.Unlock()
	return os.Stderr.Write(line)
}

func (c *logCount) String() string {
	c.mu.Lock()
	defer c.mu.Unlock()
	return fmt.Sprintf("relay connection made again %d, checks failed %d, tunnels rebuilt %d, sessions renewed %d",
		c.seen[madeAgain], c.seen[checkFailed], c.seen[rebuilt], c.seen[newSession])
}

// slowLine gives the phone's way to the relay a delay and a rate in each direction; the rest of the network stays fast.
func slowLine(t *testing.T, port int, delay time.Duration, rate string) {
	t.Helper()
	rules := []string{
		"ip link set lo mtu 1500 gso_max_segs 1",
		"tc qdisc add dev lo root handle 1: prio bands 4 priomap 3 3 3 3 3 3 3 3 3 3 3 3 3 3 3 3",
	}
	for band, side := range map[int]string{1: "dport", 2: "sport"} {
		rules = append(rules,
			fmt.Sprintf("tc qdisc add dev lo parent 1:%d handle 1%d: netem delay %dms rate %s limit 200", band, band, delay.Milliseconds(), rate),
			fmt.Sprintf("tc filter add dev lo parent 1: protocol ip prio 1 u32 match ip protocol 6 0xff match ip %s %d 0xffff flowid 1:%d", side, port, band))
	}
	for _, rule := range rules {
		args := strings.Fields(rule)
		if said, err := exec.Command(args[0], args[1:]...).CombinedOutput(); err != nil {
			t.Fatalf("%s: %v: %s", rule, err, said)
		}
	}
}

// A large answer loads over a slow line, and the app checks the tunnel or dials beside it: is the answer later, and is
// the tunnel ever taken for dead?
func TestLabAnswerOverSlowLine(t *testing.T) {
	l := newLab(t, 960)
	usePhoneKey(t)
	slowLine(t, l.link.port(), 150*time.Millisecond, "400kbit")
	time.Sleep(time.Second)
	c := dialEcho(t, mustStart(t, l, "slow"))
	echo(t, c, 20*time.Second)
	echo(t, c, 20*time.Second)
	seen := countLog(t)
	load := func(what string) {
		start := time.Now()
		_ = c.SetDeadline(start.Add(40 * time.Second))
		if _, err := c.Write([]byte{labAskLarge}); err != nil {
			t.Fatal(err)
		}
		if n, err := io.ReadFull(c, make([]byte, labLargeAnswer)); err != nil {
			t.Fatalf("%s: %d bytes of the answer after %v: %v", what, n, elapsed(start), err)
		}
		report(t, what, time.Since(start), 300*time.Millisecond)
	}
	load("90 kB, nothing beside it")
	for _, at := range []time.Duration{300, 900, 1500} {
		for _, beside := range []string{"a check", "a dial"} {
			time.Sleep(1500 * time.Millisecond)
			ended := make(chan struct{})
			go func() {
				defer close(ended)
				time.Sleep(at * time.Millisecond)
				start := time.Now()
				if beside == "a check" {
					t.Logf("CHECK %s", CheckTunnel("slow", 20_000))
					return
				}
				port, err := StartForward("slow", l.address, labEchoPort)
				if err != nil {
					t.Errorf("the dial beside the answer: %v", err)
					return
				}
				other, err := net.Dial("tcp", net.JoinHostPort("127.0.0.1", itoa(port)))
				if err != nil {
					t.Error(err)
					return
				}
				defer other.Close()
				_ = other.SetDeadline(start.Add(30 * time.Second))
				if _, err := other.Write([]byte{'x'}); err == nil {
					_, err = io.ReadFull(other, make([]byte, 1))
				}
				if err != nil {
					t.Errorf("the dial beside the answer: %v", err)
					return
				}
				report(t, "the dial beside 90 kB", time.Since(start), 300*time.Millisecond)
			}()
			load("90 kB, " + beside + " beside it")
			<-ended
		}
	}
	t.Logf("COUNT slow line: %v", seen)
}

// A minute without network, every packet lost: what the phone sends to the relay meanwhile. LAB_HOW says what the app does:
// "once" dials beside its open connection after a second, "again" dials as soon as the last dial failed, "told" tells the
// bridge that the network is gone, "toldagain" does and still dials.
func TestLabMinuteWithoutNetwork(t *testing.T) {
	how := os.Getenv("LAB_HOW")
	const lasts = time.Minute
	// A phone that is back on a network has an interface; with the loopback alone the library switches itself off again.
	if said, err := exec.Command("sh", "-c", "ip link add phone0 type dummy && ip addr add 10.77.0.2/24 dev phone0 && ip link set phone0 up && ip route add default via 10.77.0.1").CombinedOutput(); err != nil {
		t.Fatalf("no interface: %v: %s", err, said)
	}
	l := newLab(t, 961)
	usePhoneKey(t)
	rtt := loopbackRTT(t)
	c := dialEcho(t, mustStart(t, l, "minute"))
	echo(t, c, 10*time.Second)
	time.Sleep(2 * time.Second)
	heedNetworkDown(t, currentForward(t, "minute").client.(clientTunnel))
	seen := countLog(t)
	t.Setenv("LAB_LOSES", "1")
	l.link.hold(true)
	start := time.Now()
	back := start.Add(lasts)
	ctx, cancel := context.WithDeadline(context.Background(), back.Add(20*time.Second))
	defer cancel()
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
	dials := 0
	dialled := make(chan struct{})
	go func() {
		defer close(dialled)
		if strings.HasPrefix(how, "told") {
			NetworkChanged(false)
		}
		if how == "told" {
			time.Sleep(time.Until(back) - time.Second)
		}
		for time.Sleep(time.Second); ctx.Err() == nil; time.Sleep(time.Second) {
			dials++
			port, err := StartForward("minute", l.address, labEchoPort)
			if err == nil {
				if c, err := net.Dial("tcp", net.JoinHostPort("127.0.0.1", itoa(port))); err == nil {
					ask(c, "a new one")
				}
				return
			}
			if how == "once" {
				return
			}
		}
	}()
	// What was sent in each ten seconds.
	var tries, sent []int
	lastTry := time.Duration(0)
	triesBefore, sentBefore, triesAt := 0, 0, 0
	for second := 1; second <= int(lasts/time.Second); second++ {
		time.Sleep(time.Until(start.Add(time.Duration(second)*time.Second - 20*time.Millisecond)))
		nowTries, nowSent := l.link.sent(t)
		if nowTries > triesAt {
			triesAt, lastTry = nowTries, time.Duration(second)*time.Second
		}
		if second%10 == 0 {
			tries, sent = append(tries, nowTries-triesBefore), append(sent, nowSent-sentBefore)
			triesBefore, sentBefore = nowTries, nowSent
		}
	}
	l.link.hold(false)
	if strings.HasPrefix(how, "told") {
		NetworkChanged(true)
	}
	t.Logf("COUNT minute, %s: %d tries to reach the relay %v, the last in second %d; %d packets in all %v; %v",
		how, triesBefore, tries, int(lastTry.Seconds()), sentBefore, sent, seen)
	select {
	case <-works:
		report(t, "a minute without network, "+how, time.Since(back), rtt)
	case <-ctx.Done():
		t.Logf("MEASURE a minute without network, %s: no answer in 20 s", how)
	}
	cancel()
	<-dialled
	t.Logf("COUNT dials, %s: %d", how, dials)
}

var packets = regexp.MustCompile(`counter (tries|sent) \{\s*packets (\d+)`)

// sent is how many connections to the link were asked for, and how many packets left for it, since its silence began.
func (l *pausableLink) sent(t *testing.T) (tries, all int) {
	t.Helper()
	said, err := exec.Command("nft", "list", "counters", "table", "inet", fmt.Sprintf("lab%d", l.port())).CombinedOutput()
	if err != nil {
		t.Fatalf("nft: %v: %s", err, said)
	}
	for _, found := range packets.FindAllSubmatch(said, -1) {
		n, _ := strconv.Atoi(string(found[2]))
		if string(found[1]) == "tries" {
			tries = n
		} else {
			all = n
		}
	}
	return tries, all
}
