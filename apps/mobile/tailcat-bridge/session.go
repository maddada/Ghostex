package tailcatbridge

import (
	"context"
	"errors"
	"time"
)

// sessionGrace is how much later than the hello's answer the session's may come: both make the same way.
const sessionGrace = 75 * time.Millisecond

// sessionAgainMax bounds the first wait of renewSession: the round trip it goes by can hold the relay's connect too.
const sessionAgainMax = 1500 * time.Millisecond

// sessionAgain is how long a request for a session may stay unanswered. The next one takes it back, so an answer on
// its way needs the time to arrive.
func sessionAgain(rtt time.Duration) time.Duration {
	return max(500*time.Millisecond, 2*rtt+100*time.Millisecond)
}

// beginSession asks for the WireGuard session as soon as the client can send, and returns once it answered.
//
// CDXC:RemotePairing 2026-12-31 WHY:
// A new tunnel said hello, waited for the answer, and only the first connection through it then agreed on the session: a round trip each, 300 ms on a slow mobile link. The computer keeps the phone's key from earlier hellos, so it answers both at once. A computer whose helper started again since drops the session's first packet; awaitSession then asks again, and the start takes as long as before.
func beginSession(ctx context.Context, client tunnel) {
	for errors.Is(client.SessionPing(ctx), errNoSessionPing) {
		// Still being set up.
		select {
		case <-ctx.Done():
			return
		case <-time.After(2 * time.Millisecond):
		}
	}
}

// awaitSession gives the session's answer a moment to arrive behind the hello's, and has it asked for again when it
// does not.
func (f *forward) awaitSession() {
	for end := time.Now().Add(sessionGrace); !f.client.SessionSince(time.Time{}); time.Sleep(2 * time.Millisecond) {
		if f.ctx.Err() != nil {
			return
		}
		if time.Now().After(end) {
			go f.renewSession()
			return
		}
	}
}

// renewSession asks the computer for a new session until there is one.
//
// CDXC:RemotePairing 2026-12-31 WHY:
// WireGuard drops a request that arrives within 20 ms of the one before, and asks again by itself only after 5 s. A relay link that stalled for a moment delivers two requests at once, so the first connection through a new tunnel could wait those 5 s.
//
// CDXC:RemotePairing 2027-01-01 WHY:
// That the library agreed on a session does not prove it. When a request is taken back in the instant its answer is being worked out, the library keeps a session whose answers it cannot assign any more, and notices only after 15 s. So a session counts once something came through it, and is asked for again otherwise.
func (f *forward) renewSession() {
	ctx, cancel := context.WithTimeout(f.ctx, dialTimeout)
	defer cancel()
	answered := make(chan struct{}, 1)
	most := max(sessionAgainMax, f.answerTime()*5/4+100*time.Millisecond)
	for wait := min(sessionAgain(f.roundTrip()), most); ; wait *= 2 {
		f.client.RenewSession()
		asked := time.Now()
		go func() {
			if f.client.SessionPing(ctx) == nil {
				select {
				case answered <- struct{}{}:
				default:
				}
			}
		}()
		select {
		case <-answered:
			return
		case <-ctx.Done():
			return
		case <-time.After(wait):
		}
		if !f.client.SessionSince(asked) {
			continue
		}
		// The ping can wait behind other data in a session that is there.
		select {
		case <-answered:
			return
		case <-ctx.Done():
			return
		case <-time.After(wait):
		}
		if f.heardSince(asked) {
			return
		}
	}
}
