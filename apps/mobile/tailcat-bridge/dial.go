package tailcatbridge

import (
	"context"
	"errors"
	"fmt"
	"log"
	"strings"
	"sync"
	"time"
)

// defaultStagger is the head start each Easy Connect address has over the next one.
const defaultStagger = 600 * time.Millisecond

var errCalledOff = errors.New("tailcat: the dial was called off")

// errOvertaken ends a dial whose machine is connected through another address that a later dial chose.
var errOvertaken = errors.New("tailcat: a later dial connected through another address")

var (
	// lastTurn counts the dials, so it is known which of two was asked for later. Guarded by the package's mu.
	lastTurn int
	// dials holds each machine's dials that have not ended, those not started yet included. Guarded by the package's mu.
	dials = map[string]map[*Dial]bool{}
)

// Dial is one attempt to reach a computer through its Easy Connect addresses. Its caller can call it off.
type Dial struct {
	id        string
	addresses []string
	stagger   time.Duration
	// patience is how long a tunnel that is there already may take to answer.
	patience time.Duration
	ctx      context.Context
	cancel   context.CancelFunc
	turn     int

	mu      sync.Mutex
	address int
	reused  bool
}

// NewDial prepares an attempt to reach machine id. From here on StopForward ends it, started or not.
func NewDial(id string) *Dial {
	ctx, cancel := context.WithCancel(context.Background())
	// As long as it took before such a tunnel was repaired: the check, then a new tunnel's own time.
	d := &Dial{id: id, stagger: defaultStagger, patience: pathPingTimeout + reachabilityTimeout, ctx: ctx, cancel: cancel}
	mu.Lock()
	defer mu.Unlock()
	lastTurn++
	d.turn = lastTurn
	if dials[id] == nil {
		dials[id] = map[*Dial]bool{}
	}
	dials[id][d] = true
	return d
}

func (d *Dial) ended() {
	d.cancel()
	mu.Lock()
	defer mu.Unlock()
	delete(dials[d.id], d)
	if len(dials[d.id]) == 0 {
		delete(dials, d.id)
	}
}

// AddAddress adds one of the machine's addresses, in the order they are preferred.
func (d *Dial) AddAddress(address string) {
	if address = strings.TrimSpace(address); address != "" {
		d.addresses = append(d.addresses, address)
	}
}

// SetStagger sets the head start of each address over the next one, in milliseconds.
func (d *Dial) SetStagger(ms int) {
	if ms > 0 {
		d.stagger = time.Duration(ms) * time.Millisecond
	}
}

// Cancel ends the attempt: Start returns at once. A tunnel only this attempt waits for is stopped; one in use stays.
func (d *Dial) Cancel() { d.ended() }

// Address is which address answered, 0 for the first.
func (d *Dial) Address() int {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.address
}

// Reused reports whether the tunnel that answered was there already.
func (d *Dial) Reused() bool {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.reused
}

// lane is one address's way through a dial.
type lane struct {
	index  int
	f      *forward
	port   int
	reused bool
	err    error
}

// Start returns a loopback port that leads to remotePort of the machine, through the first address that answers.
//
// CDXC:RemotePairing 2026-12-30 WHY:
// The addresses were dialled one after the other, so a relay that did not answer cost its whole 20 s before the next one was asked. Now the next address starts after a short head start, or at once when the relay before it was silent lately (noteRelay). Two addresses on one relay still take turns: a relay delivers a key's traffic only to that key's newest connection, so dialled together they would starve each other.
func (d *Dial) Start(remotePort int) (int, error) {
	defer d.ended()
	if len(d.addresses) == 0 {
		return 0, errors.New("tailcat token is empty")
	}
	if remotePort < 1 || remotePort > 65535 {
		return 0, fmt.Errorf("remote port %d is out of range", remotePort)
	}
	log.Printf("tailcat[%s]: dial remotePort=%d addresses=%d", d.id, remotePort, len(d.addresses))

	results := make(chan lane, len(d.addresses))
	running := map[int]string{}
	waiting := make([]int, len(d.addresses))
	for i := range waiting {
		waiting[i] = i
	}
	// hadHeadStart are the addresses that began before the others and could have answered by now.
	hadHeadStart := map[int]bool{}
	var failed []int
	startNext := func() bool {
		for at, index := range waiting {
			relay := relayName(d.addresses[index])
			taken := false
			for _, other := range running {
				taken = taken || other == relay
			}
			if taken {
				continue
			}
			waiting = append(waiting[:at:at], waiting[at+1:]...)
			running[index] = relay
			hadHeadStart[index] = !relaySilentLately(d.addresses[index])
			go func() {
				l := d.acquire(d.addresses[index], remotePort)
				l.index = index
				results <- l
			}()
			return true
		}
		return false
	}
	startNext()
	headStart := func() time.Duration {
		for index := range running {
			if hadHeadStart[index] {
				return d.stagger
			}
		}
		return 0
	}
	// A lane that gets through although nobody waits for it any more must not keep its tunnel.
	defer func() { go dropLate(d.id, results, len(running)) }()
	head := time.NewTimer(headStart())
	defer head.Stop()
	var firstErr error
	firstErrIndex := len(d.addresses)
	for {
		select {
		case <-d.ctx.Done():
			// The lanes see the same end and let go of what they waited for.
			return 0, errCalledOff
		case <-head.C:
			if startNext() {
				head.Reset(d.stagger)
			}
		case l := <-results:
			delete(running, l.index)
			if l.err == nil {
				if !connected(d, l.f) {
					return 0, errOvertaken
				}
				d.mu.Lock()
				d.address, d.reused = l.index, l.reused
				d.mu.Unlock()
				if !l.reused {
					d.noteRelays(l.index, running, failed, hadHeadStart)
				}
				log.Printf("tailcat[%s]: forwarding 127.0.0.1:%d -> peer:%d (address %d, reused=%v)", d.id, l.port, remotePort, l.index, l.reused)
				return l.port, nil
			}
			failed = append(failed, l.index)
			if l.index < firstErrIndex {
				firstErr, firstErrIndex = l.err, l.index
			}
			if startNext() {
				head.Reset(d.stagger)
			} else if len(running) == 0 {
				return 0, firstErr
			}
		}
	}
}

// noteRelays remembers which relays stayed silent although they had a head start over the address that answered. A
// tunnel that was there already says nothing about them: it only had to be asked.
func (d *Dial) noteRelays(answered int, running map[int]string, failed []int, hadHeadStart map[int]bool) {
	relay := relayName(d.addresses[answered])
	for index, other := range running {
		if index < answered && other != relay && hadHeadStart[index] {
			noteRelay(d.addresses[index], true)
		}
	}
	for _, index := range failed {
		if relayName(d.addresses[index]) != relay {
			noteRelay(d.addresses[index], true)
		}
	}
	noteRelay(d.addresses[answered], false)
}

// dropLate closes the tunnels of lanes that ended after their dial did, unless the machine uses them.
func dropLate(id string, results <-chan lane, lanes int) {
	for range lanes {
		l := <-results
		if l.err != nil {
			continue
		}
		mu.Lock()
		if used := current[id]; used != l.f && l.f.waiters <= 0 {
			replacedBy := ""
			if used != nil {
				replacedBy = used.token
			}
			// A tunnel that was there already may carry the connection the app has now.
			if !l.f.staysBeside(replacedBy) {
				retireLocked(l.f, replacedBy)
			}
		}
		mu.Unlock()
	}
}

// acquire returns a tunnel to one address that answers: the one there is, checked and repaired, or a new one.
func (d *Dial) acquire(address string, remotePort int) lane {
	ctx, id := d.ctx, d.id
	for attempt := 0; ; attempt++ {
		f, port, reused, err := ensureForward(d, address, remotePort)
		if errors.Is(err, errCalledOff) {
			return lane{err: err}
		}
		if err != nil {
			log.Printf("tailcat[%s]: could not open a loopback listener: %v", id, err)
			return lane{err: err}
		}
		if !reused {
			go settle(f)
		} else if !f.settled() {
			log.Printf("tailcat[%s]: waiting for the tunnel already connecting", id)
		} else {
			f.leave()
			err := d.reuse(f)
			if err == nil {
				return lane{f: f, port: port, reused: true}
			}
			if ctx.Err() != nil {
				return lane{err: errCalledOff}
			}
			if errors.Is(err, errSilent) && f.carriesSSH() {
				return lane{err: fmt.Errorf("tailcat: cannot reach paired machine: %w", err)}
			}
			stopForwardIf(id, f)
			if attempt == 0 {
				log.Printf("tailcat[%s]: rebuilding the tunnel: %v", id, err)
				continue
			}
			// The forward another caller built while this one was checking is dead too.
			return lane{err: fmt.Errorf("tailcat: cannot reach paired machine: %w", err)}
		}
		select {
		case <-f.ready:
		case <-ctx.Done():
			f.leave()
			return lane{err: errCalledOff}
		}
		f.leave()
		if f.readyErr != nil {
			return lane{err: f.readyErr}
		}
		return lane{f: f, port: port}
	}
}

// reuse checks a tunnel that is there already and repairs it in place.
//
// CDXC:RemotePairing 2026-12-31 WHY:
// The app dials beside an SSH connection that went silent. A tunnel that stayed silent over one repair was stopped, 3 to 6 s after the dial began, and the connection in it with it, although it would have gone on by itself once the network was back. While nothing at all comes from the computer a new tunnel gets no further either: it goes the same way, and one relay serves only the newest of two tunnels with one key. So a tunnel with an SSH connection in it is repaired until it answers or the dial's time is over, and it stays after that too: the connection's own watch decides when it is lost.
func (d *Dial) reuse(f *forward) error {
	ctx, cancel := context.WithTimeout(d.ctx, d.patience)
	defer cancel()
	for {
		_, err := f.check(ctx, false, 1)
		if err != nil && ctx.Err() != nil {
			return errSilent
		}
		if !errors.Is(err, errSilent) || !f.carriesSSH() {
			return err
		}
	}
}

// settle runs a new tunnel's rendezvous and tells everyone who waits for it.
func settle(f *forward) {
	err := rendezvous(f)
	if err != nil {
		// First, so nobody can find the failed tunnel once it counts as settled.
		stopForwardIf(f.id, f)
	}
	f.readyErr = err
	close(f.ready)
	if err == nil {
		go reportLinkPath(f)
		go f.meetRelay()
		go rememberRelay(f.token)
	}
}

// leave ends one caller's wait for a tunnel that is still connecting; the last one to go takes the tunnel along.
func (f *forward) leave() {
	mu.Lock()
	defer mu.Unlock()
	f.waiters--
	if f.waiters <= 0 && !f.settled() {
		stopLocked(f)
	}
}
