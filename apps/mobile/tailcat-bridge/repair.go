package tailcatbridge

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net"
	"time"

	"tailscale.com/ipn/ipnstate"
)

const (
	// A settled tunnel answers within one round trip; these bound the wait for it before its links are made again.
	quickCheckMin     = 700 * time.Millisecond
	quickCheckMax     = 1500 * time.Millisecond
	quickCheckUnknown = time.Second

	// A repaired tunnel first connects to its relay (three to four round trips), then answers.
	repairWaitMin = 2 * time.Second
	repairWaitMax = 5 * time.Second

	// pingEvery spaces the pings of one check: the first ones can be sent before the computer knows this phone again.
	pingEvery = 250 * time.Millisecond

	// freshAnswer is how long an answer proves a tunnel. The app starts the tunnel first and signs in over it a moment
	// later, so the second caller usually finds one that answered just now.
	freshAnswer = time.Second

	// relayIsNew is how long after a repair a relay that speaks up does so over the connection the repair asked for. The
	// library dials the relay every 1.5 s until it gets through, and a gap in the network can outlast a whole check.
	relayIsNew = 10 * time.Second

	// networkRepairs is how often a tunnel is repaired after a network change before it is left to the next dial.
	networkRepairs = 4
)

var errTunnelDead = errors.New("the tunnel does not answer, also over a new relay connection")

// errSilent is a tunnel over which nothing at all comes from the computer; without it the path answered, but not the
// session.
var errSilent = fmt.Errorf("%w: nothing comes from the computer", errTunnelDead)

// errRelayBack is a silent tunnel whose relay can be reached again while the tunnel's own try has not got through.
var errRelayBack = fmt.Errorf("%w: its relay is back", errSilent)

// checkRun is one check of a settled tunnel; callers that come while it runs share it.
type checkRun struct {
	done     chan struct{}
	relink   chan struct{} // asks for a repair now, for a network that changed meanwhile
	err      error
	repaired bool
	took     time.Duration
}

func clampDuration(d, low, high time.Duration) time.Duration { return min(max(d, low), high) }

func quickCheckLimit(rtt time.Duration) time.Duration {
	if rtt <= 0 {
		return quickCheckUnknown
	}
	return clampDuration(3*rtt+100*time.Millisecond, quickCheckMin, quickCheckMax)
}

func repairLimit(rtt time.Duration) time.Duration {
	return clampDuration(12*rtt+500*time.Millisecond, repairWaitMin, repairWaitMax)
}

// check asks the computer whether the tunnel still works and repairs it in place when it does not.
//
// CDXC:RemotePairing 2026-12-30 WHY:
// The check of a tunnel being reused was one disco ping with 4 s to answer, and a tunnel that failed it was thrown away. Most tunnels that fail only lost their relay connection (another network, iOS suspended the app, a NAT that forgot it), and a new relay connection under the same tunnel takes three to four round trips and keeps the SSH connections inside it.
// A disco pong alone does not prove the tunnel: it answers outside WireGuard, so after the computer's helper restarted it can come back while every dial still hangs in the old session. So a check wants an answer through the session, and a session that stays silent after the path answered is renewed.
func (f *forward) check(ctx context.Context, relinkFirst bool, repairs int) (*checkRun, error) {
	if relinkFirst {
		f.forgetAnswer()
	}
	f.checkMu.Lock()
	run := f.checking
	if run == nil && !relinkFirst && f.justAnswered() {
		f.checkMu.Unlock()
		return &checkRun{}, nil
	}
	if run == nil {
		run = &checkRun{done: make(chan struct{}), relink: make(chan struct{}, 1)}
		f.checking = run
		go f.runCheck(run, relinkFirst, repairs)
	} else if relinkFirst {
		select {
		case run.relink <- struct{}{}:
		default:
		}
	}
	f.checkMu.Unlock()
	select {
	case <-run.done:
		return run, run.err
	case <-ctx.Done():
		return nil, ctx.Err()
	}
}

func (f *forward) runCheck(run *checkRun, relinkFirst bool, repairs int) {
	start := time.Now()
	run.err = f.checkAndRepair(run, relinkFirst, repairs)
	run.took = time.Since(start)
	f.checkMu.Lock()
	f.checking = nil
	f.checkMu.Unlock()
	switch {
	case run.err != nil:
		log.Printf("tailcat[%s]: tunnel check failed after %v: %v", f.id, elapsed(start), run.err)
	case run.repaired:
		log.Printf("tailcat[%s]: tunnel repaired in %v", f.id, elapsed(start))
	}
	close(run.done)
}

// checkAndRepair asks and repairs until the tunnel answers.
//
// CDXC:RemotePairing 2026-12-31 WHY:
// Pings wait behind the data on a slow link. Someone loading a large answer over one had its tunnel counted as dead when the app dialled beside it: the relay connection was made again, which threw away what was on its way, and a tunnel still silent after that was stopped with the answer in it. Data that keeps coming proves a tunnel as well as a pong does. At first only what came late counts, because the relay can still hold data for a phone whose way out is gone; over a new relay connection everything does.
//
// CDXC:RemotePairing 2027-01-01 WHY:
// After 12 to 17 s without the network the tunnel needed up to a second longer than a new one. The relay connection of the repair before got through by itself when the network was back, but the next check had begun meanwhile and made it again, often a few milliseconds later. So a relay that spoke up during a check, soon after a repair, gives the computer one more wait to answer.
// SEE-ALSO: knock.go (when a silent relay connection is made again)
func (f *forward) checkAndRepair(run *checkRun, relinkFirst bool, repairs int) error {
	limit := quickCheckLimit(f.roundTrip())
	if !f.linked() {
		limit = repairLimit(f.roundTrip())
	}
	waited := false
	for repaired := 0; ; {
		if !relinkFirst {
			asked := time.Now()
			since := asked
			if repaired == 0 {
				since = since.Add(limit / 2)
			}
			answer := f.probe(run, limit)
			if answer == nil {
				return nil
			}
			if f.ctx.Err() != nil {
				return fmt.Errorf("the tunnel was stopped: %w", f.ctx.Err())
			}
			if !errors.Is(answer, errNetworkChanged) && f.heardSince(since) {
				return nil
			}
			back := errors.Is(answer, errRelayBack) && repaired < networkRepairs
			if repaired >= repairs && !back && !errors.Is(answer, errNetworkChanged) {
				return answer
			}
			if !waited && !back && !errors.Is(answer, errNetworkChanged) && time.Since(f.relinkedAt) < relayIsNew && f.client.RelayHeard().After(asked) {
				waited = true
				continue
			}
		}
		relinkFirst = false
		if !f.client.Relink() {
			return errTunnelDead
		}
		f.relinkedAt = time.Now()
		repaired++
		run.repaired = true
		limit = repairLimit(f.roundTrip())
	}
}

var errNetworkChanged = errors.New("the network changed during the check")

// linked reports whether the relay connection of the last repair got through; the one before any repair did.
func (f *forward) linked() bool {
	return f.relinkedAt.IsZero() || f.client.RelayHeard().After(f.relinkedAt)
}

// probe says hello again and pings until the computer answers through the tunnel or limit passed. While the relay can't
// be reached either, a relay connection that worked before gets as long again as a repair would.
//
// CDXC:RemotePairing 2027-01-01 WHY:
// After the computer's helper restarted, it answered over the relay within a second, but the new session needed a little longer than the check had. So a relay connection that worked was made again, which took another second. One over which the computer answers is now kept while the session is renewed.
func (f *forward) probe(run *checkRun, limit time.Duration) error {
	ctx, cancel := context.WithCancel(f.ctx)
	defer cancel()
	linked := f.linked()
	over := time.After(limit)
	knocks := make(chan knocked, 1)
	var relay []string
	if f.roundTrip() < knockMaxTrip {
		relay = relayAddresses(f.token)
	}
	away, reached, late := f.relayAway, false, false
	defer func() { f.relayAway = len(relay) > 0 && late && !reached }()
	if len(relay) > 0 {
		// A repair's own connection goes first, unless it began while the relay was out of reach.
		wait := knockEvery
		if linked {
			wait = limit / 2
		} else if away {
			wait = 0
		}
		knock := knockRelay
		knocking := time.AfterFunc(wait, func() { knock(ctx, relay, knocks) })
		defer knocking.Stop()
	}
	var giveUp <-chan time.Time
	path := make(chan *ipnstate.PingResult, 1)
	session := make(chan error, 1)
	send := func() {
		// A helper that restarted forgot this phone and drops its pings until it hears the hello again.
		go func() { _, _ = f.client.Ping(ctx) }()
		go func() {
			if res, err := f.client.DiscoPing(ctx); err == nil {
				select {
				case path <- res:
				default:
				}
			}
		}()
		go func() {
			if err := f.client.SessionPing(ctx); err == nil || errors.Is(err, errNoSessionPing) {
				select {
				case session <- err:
				default:
				}
			}
		}()
	}
	start := time.Now()
	send()
	again := time.NewTicker(pingEvery)
	defer again.Stop()
	var renew <-chan time.Time
	var renewed time.Time
	var renewWait time.Duration
	pathAnswered, sessionless, agreed := false, false, false
	for {
		select {
		case res := <-path:
			f.notePath(pathOf(f.token, res.Endpoint, res.LatencySeconds))
			if sessionless {
				f.noteRoundTrip(time.Since(start))
				return nil
			}
			if !pathAnswered {
				pathAnswered = true
				// A session that only ran out needs one more round trip for its handshake; one that needs longer is lost.
				rtt := time.Duration(res.LatencySeconds * float64(time.Second))
				renew = time.After(rtt*5/4 + 100*time.Millisecond)
				renewWait = sessionAgain(rtt)
			}
		case err := <-session:
			if err != nil {
				// This library cannot ask the session, so the path's answer has to do.
				sessionless = true
				if pathAnswered {
					return nil
				}
				continue
			}
			f.noteRoundTrip(time.Since(start))
			return nil
		case <-renew:
			renew = time.After(renewWait)
			renewWait *= 2
			if !renewed.IsZero() && !agreed && f.client.SessionSince(renewed) {
				// Its answer may still be on its way; one that stays silent is no session (renewSession).
				agreed = true
				continue
			}
			agreed = false
			log.Printf("tailcat[%s]: the path answers, the session does not; starting a new one", f.id)
			f.client.RenewSession()
			renewed = time.Now()
			send()
		case <-again.C:
			send()
		case <-run.relink:
			return errNetworkChanged
		case k := <-knocks:
			reached = true
			switch {
			case pathAnswered:
			case linked && late && k.lost:
				return f.unanswered(pathAnswered, start)
			case linked && late:
				// What the stall held back is on its way now, and so is its answer.
				giveUp = time.After(f.roundTrip()*5/4 + 50*time.Millisecond)
			case !linked && (k.lost || away) && !f.linked():
				// The tunnel's own try got lost with the others. One that began when the relay could be reached is left alone.
				return errRelayBack
			}
		case <-over:
			late = true
			if pathAnswered {
				// The relay connection works, only the session is missing: time for two requests, of which one may get lost.
				giveUp = time.After(repairLimit(f.roundTrip()) / 2)
				continue
			}
			if linked && !reached && !pathAnswered && len(relay) > 0 {
				giveUp = time.After(repairLimit(f.roundTrip()))
				continue
			}
			return f.unanswered(pathAnswered, start)
		case <-giveUp:
			return f.unanswered(pathAnswered, start)
		case <-ctx.Done():
			return f.unanswered(pathAnswered, start)
		}
	}
}

func (f *forward) unanswered(pathAnswered bool, start time.Time) error {
	if !pathAnswered {
		return fmt.Errorf("%w (%v)", errSilent, elapsed(start))
	}
	return fmt.Errorf("%w (%v)", errTunnelDead, elapsed(start))
}

// dial opens a connection to a port of the computer.
//
// CDXC:RemotePairing 2026-12-31 WHY:
// A tunnel that answered within the last second is used without asking it again. When its relay link died just then, the connection waited 20 s and more, because nothing looked at the tunnel any more. So the tunnel is checked for a connection that is overdue, and once it answers the connection is asked for again: the first request repeats itself only after 1, 3 and 7 s.
func (f *forward) dial(ctx context.Context, port uint16) (net.Conn, error) {
	ctx, done := context.WithCancel(ctx)
	defer done()
	type answer struct {
		conn net.Conn
		err  error
	}
	answers := make(chan answer, 2)
	ask := func() {
		start := time.Now()
		conn, err := f.client.DialTCPPort(ctx, port)
		if err == nil {
			// The hello's time includes the way to the relay; this is the first plain round trip of a new tunnel.
			f.noteRoundTrip(time.Since(start))
		}
		answers <- answer{conn, err}
	}
	go ask()
	asked := 1
	// A third of a check's wait is just over a round trip; the check then takes its own time before it repairs anything.
	unanswered := time.NewTimer(quickCheckLimit(f.roundTrip()) / 3)
	defer unanswered.Stop()
	checked := make(chan error, 1)
	for {
		select {
		case a := <-answers:
			asked--
			if asked > 0 {
				if a.err != nil {
					continue
				}
				go func() {
					if late := <-answers; late.err == nil {
						_ = late.conn.Close()
					}
				}()
			}
			return a.conn, a.err
		case <-unanswered.C:
			if !f.settled() {
				continue
			}
			go func() {
				f.forgetAnswer()
				_, err := f.check(ctx, false, 1)
				checked <- err
			}()
		case err := <-checked:
			if err == nil {
				asked++
				go ask()
			}
		}
	}
}

// NetworkChanged tells every tunnel that the phone moved to another network (online), or has none.
//
// CDXC:RemotePairing 2026-12-30 WHY:
// On Android the tunnel library looks at the interfaces only every ten minutes and relies on the app to tell it of a change; nothing did, so after Wi-Fi to mobile data every tunnel sat on a dead relay connection until a request timed out. The sockets of the network before are gone for good, so the links are made again at once, without asking first whether they still answer. Without a network the relay connections stop: each would otherwise retry every few seconds.
// SEE-ALSO: apps/mobile/app/modules/ghostex-native/android/src/main/java/expo/modules/ghostexnative/GhostexNetworkObserver.kt, apps/mobile/app/modules/ghostex-native/ios/GhostexNetworkObserver.swift
func NetworkChanged(online bool) {
	if online {
		forgetSilentRelays()
	}
	tunnels := allForwards()
	log.Printf("tailcat: network changed, online=%v (%d tunnels)", online, len(tunnels))
	for _, f := range tunnels {
		if !online {
			f.client.SetOnline(false)
			continue
		}
		f.client.NoteNetwork()
		if !f.settled() {
			// Its hello goes out again by itself; it only needs a relay connection on the new network.
			f.client.Relink()
			continue
		}
		go func() { _, _ = f.check(f.ctx, true, networkRepairs) }()
	}
}

// AppResumed checks every tunnel after the app came back to the front, and repairs those the system cut off meanwhile.
func AppResumed() {
	for _, f := range allForwards() {
		if f.settled() {
			go func() { _, _ = f.check(f.ctx, false, 1) }()
		}
	}
}

// CheckTunnel checks the machine's tunnel in use, repairs it when it does not answer, and returns
// {"alive":bool,"ms":N,"repaired":bool} as JSON, or the empty string when the machine has no tunnel.
func CheckTunnel(id string, timeoutMs int) string {
	mu.Lock()
	f := current[id]
	mu.Unlock()
	if f == nil {
		return ""
	}
	ctx, cancel := context.WithTimeout(f.ctx, time.Duration(max(timeoutMs, 1))*time.Millisecond)
	defer cancel()
	start := time.Now()
	run, err := f.check(ctx, false, 1)
	answer := struct {
		Alive    bool `json:"alive"`
		Ms       int  `json:"ms"`
		Repaired bool `json:"repaired"`
	}{Alive: err == nil, Ms: int(time.Since(start).Milliseconds()), Repaired: run != nil && run.repaired}
	encoded, err := json.Marshal(answer)
	if err != nil {
		return ""
	}
	return string(encoded)
}

func allForwards() []*forward {
	mu.Lock()
	defer mu.Unlock()
	var all []*forward
	for _, byAddress := range forwards {
		for _, f := range byAddress {
			all = append(all, f)
		}
	}
	for _, leaving := range retired {
		for f := range leaving {
			all = append(all, f)
		}
	}
	return all
}
