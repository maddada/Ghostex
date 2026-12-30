package tailcatbridge

import (
	"context"
	"errors"
	"time"
)

// sessionGrace is how much later than the hello's answer the session's may come: both make the same way.
const sessionGrace = 75 * time.Millisecond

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
	for end := time.Now().Add(sessionGrace); !f.client.SessionUp(); time.Sleep(2 * time.Millisecond) {
		if f.ctx.Err() != nil {
			return
		}
		if time.Now().After(end) {
			f.client.RenewSession()
			go func() {
				ctx, cancel := context.WithTimeout(f.ctx, dialTimeout)
				defer cancel()
				_ = f.client.SessionPing(ctx)
			}()
			return
		}
	}
}
