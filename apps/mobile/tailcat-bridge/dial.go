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

// Dial is one attempt to reach a computer through its Easy Connect addresses. Its caller can call it off.
type Dial struct {
	id        string
	addresses []string
	stagger   time.Duration
	ctx       context.Context
	cancel    context.CancelFunc

	mu      sync.Mutex
	address int
	reused  bool
}

// NewDial prepares an attempt to reach machine id.
func NewDial(id string) *Dial {
	ctx, cancel := context.WithCancel(context.Background())
	return &Dial{id: id, stagger: defaultStagger, ctx: ctx, cancel: cancel}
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
func (d *Dial) Cancel() { d.cancel() }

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
// The addresses were dialled one after the other, so a relay that did not answer cost its whole 20 s before the next one was asked. Now the next address starts after a short head start. Two addresses on one relay still take turns: a relay delivers a key's traffic only to that key's newest connection, so dialled together they would starve each other.
func (d *Dial) Start(remotePort int) (int, error) {
	defer d.cancel()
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
			go func() {
				l := acquire(d.ctx, d.id, d.addresses[index], remotePort)
				l.index = index
				results <- l
			}()
			return true
		}
		return false
	}
	startNext()
	// A lane that gets through although nobody waits for it any more must not keep its tunnel.
	defer func() { go dropLate(d.id, results, len(running)) }()
	head := time.NewTimer(d.stagger)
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
				d.mu.Lock()
				d.address, d.reused = l.index, l.reused
				d.mu.Unlock()
				connected(d.id, l.f)
				log.Printf("tailcat[%s]: forwarding 127.0.0.1:%d -> peer:%d (address %d, reused=%v)", d.id, l.port, remotePort, l.index, l.reused)
				return l.port, nil
			}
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
			retireLocked(l.f, replacedBy)
		}
		mu.Unlock()
	}
}

// acquire returns a tunnel to one address that answers: the one there is, checked and repaired, or a new one.
func acquire(ctx context.Context, id, address string, remotePort int) lane {
	for attempt := 0; ; attempt++ {
		f, port, reused, err := ensureForward(id, address, remotePort)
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
			_, err := f.check(ctx, false, 1)
			if err == nil {
				return lane{f: f, port: port, reused: true}
			}
			if ctx.Err() != nil {
				return lane{err: errCalledOff}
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
