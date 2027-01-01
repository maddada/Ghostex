// Package tailcatbridge is the gomobile-bound glue between the Ghostex mobile
// app and the tailcat library. It runs tailcat clients in-process and exposes
// each paired machine as a loopback TCP listener, so the platform SSH stacks
// (SSHJ on Android, libssh2 on iOS) dial 127.0.0.1:<port> exactly as they
// would dial a real host, and PTY bytes never touch the JS bridge.
//
// gomobile restricts exported signatures to basic types, so the API is
// (string, int, error) shaped by design.
//
// Everything this package logs goes through the standard library logger, which
// gomobile routes to logcat (tag "GoLog") on Android and to the unified log on
// iOS. Those lines are the only on-device view of the tunnel, so every line is
// prefixed with "tailcat[<id>]: " and never contains the pairing token, which
// is a secret.
package tailcatbridge

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net"
	"net/netip"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/tailscale/tailcat"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tsd"
	"tailscale.com/types/key"
)

const (
	// reachabilityTimeout bounds the cold rendezvous a fresh client performs on
	// its first use: resolving the DERP map (a network fetch unless the token
	// embeds the relay details), connecting to the relay, and completing the
	// meow handshake with the peer. tailcat gives each hello (Client.Ping) 10s
	// of its own, so a hello that ran out is sent again while this lasts.
	//
	// CDXC:RemotePairing 2026-11-08 WHY:
	// A relay address names its relay by hostname only (genkey --region=<host>),
	// so the phone's first relay connection after it wakes needs a DNS lookup
	// inside tailcat's 1.5s per-dial limit, where the public address carries the
	// relay's IPs. A hello that got through only near the end of tailcat's 10s
	// left no time for the answer, and the phone fell back to the public relays
	// although the relay worked (2026-11-07, twice). 20s gives a slow first
	// hello a second window and still falls back well before a minute.
	reachabilityTimeout = 20 * time.Second

	// pathPingTimeout bounds one disco ping that only asks which path the tunnel
	// takes; magicsock itself never reports a ping that got no answer.
	pathPingTimeout = 4 * time.Second

	// dialTimeout bounds one accepted connection's dial to the peer.
	dialTimeout = 30 * time.Second

	// retiredListenerGrace keeps a replaced loopback listener accepting long
	// enough for a concurrent StartForward caller that was handed its port to
	// dial it. Every caller dials right after StartForward returns.
	retiredListenerGrace = 30 * time.Second

	// retiredTunnelGrace is how long a tunnel the machine moved away from may
	// still carry the connections it had.
	retiredTunnelGrace = 30 * time.Second
)

// helloEvery spaces the hellos of a new tunnel. A hello sent while either side's
// relay connection is still coming up is lost, and tailcat says it again only
// after a second.
var helloEvery = []time.Duration{250 * time.Millisecond, 250 * time.Millisecond, 500 * time.Millisecond, time.Second}

// tunnel is what a forward needs of a tailcat client; tests stand in a fake.
type tunnel interface {
	Ping(ctx context.Context) (tailcat.PingResult, error)
	DiscoPing(ctx context.Context) (*ipnstate.PingResult, error)
	DialTCPPort(ctx context.Context, port uint16) (net.Conn, error)
	Close() error
	SessionPing(ctx context.Context) error
	SessionSince(start time.Time) bool
	Relink() bool
	RelayHeard() time.Time
	RenewSession()
	SetOnline(online bool)
	NoteNetwork()
}

// newTunnel makes the tailcat client for one machine address.
var newTunnel = func(id, token string, k key.NodePrivate) tunnel {
	// CDXC:RemotePairing 2026-09-15 WHY:
	// The tailcat library must be newer than v0.5.0: gxserver installs the tailcat v0.6.0 helper, which serves addresses carrying a WireGuard pre-shared key, and an older client still passes the reachability ping but never completes the handshake, so every dial hangs and the phone reports "Reached the computer, but Ghostex there did not answer".
	// SEE-ALSO: server/src/tailcat/install.rs (TAILCAT_MODULE) and the go.mod pin next to this file.
	return clientTunnel{running: new(atomic.Pointer[tsd.System]), Client: &tailcat.Client{
		Server: tailcat.Addr(withKnownRelay(token)),
		Key:    k,
		Logf:   forwardLogf(id),
	}}
}

type forward struct {
	id         string
	token      string
	remotePort int
	listener   net.Listener
	client     tunnel
	// extra are the listeners of OpenPort, by the computer's port. Guarded by mu.
	extra  map[int]net.Listener
	closed chan struct{}
	ctx    context.Context
	cancel context.CancelFunc

	// ready is closed once the first rendezvous ended; readyErr is how. Until
	// then a second caller for the same address waits on it instead of probing
	// a tunnel that is still saying hello. Both are written once, before close.
	ready    chan struct{}
	readyErr error
	// waiters are the callers waiting on ready, conns the connections open
	// through the tunnel. Both guarded by the package's mu.
	waiters int
	conns   int
	// ssh are those of conns that carry SSH, which the tunnel is there for.
	ssh int
	// asked is the last dial that wanted this tunnel, chosen the last one that
	// made it the tunnel in use (Dial.turn). Both guarded by the package's mu.
	asked  int
	chosen int

	// checking is the check of this tunnel that runs now (repair.go).
	checkMu  sync.Mutex
	checking *checkRun
	// checks counts them. Guarded by checkMu.
	checks int
	// relinked is closed when a check makes the links again. Guarded by checkMu.
	relinked chan struct{}
	// relinkedAt is when a check last made the links again. Only the check that runs touches it.
	relinkedAt time.Time
	// relayAway is the gap the last check ended in, nil when the relay could be reached. Only the check that runs touches it.
	relayAway *relayGap
	// relayMet is whether a knock got through to the relay on this network before (meetRelay).
	relayMet atomic.Bool

	// lastDialErr is the most recent per-connection dial failure, cleared on the
	// next successful dial. It has its own mutex so a dial never waits behind a
	// teardown holding the package lock across the tunnel's Close.
	errMu       sync.Mutex
	lastDialErr string
	// path is what the last disco ping said about the tunnel (see linkPath).
	path linkPath
	// rtt is how long the last answer through the tunnel took, answeredAt when
	// it came.
	rtt        time.Duration
	answeredAt time.Time
	// onlyHello is whether rtt is still the hello's, which holds the way to the relay too.
	onlyHello bool
	// heardAt is when the computer last sent something through one of conns.
	heardAt time.Time
}

// linkPath is how a tunnel reaches its computer: straight there, or through the
// relay its address names.
type linkPath struct {
	// Path is "direct" or "relay"; empty before the first check.
	Path string `json:"path"`
	// Route is "lan" or "internet" for a direct path.
	Route string `json:"route,omitempty"`
	// Relay is the relay the address meets on (a hostname, or "region N").
	Relay     string `json:"relay"`
	LatencyMs int    `json:"latencyMs,omitempty"`
}

func (f *forward) notePath(p linkPath) {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	f.path = p
}

func (f *forward) currentPath() linkPath {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	return f.path
}

// noteRoundTrip keeps an answer through the tunnel that took d. One that came after a gap in the network says little
// about the link, and the waits that go by the round trip would all grow with it, so it grows in steps.
func (f *forward) noteRoundTrip(d time.Duration) {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	if f.rtt > 0 {
		d = min(d, max(2*f.rtt, 200*time.Millisecond))
	}
	f.rtt, f.onlyHello = d, false
	f.answeredAt = time.Now()
}

// noteSlowly keeps an answer that took at most d, the way to the relay included.
func (f *forward) noteSlowly(d time.Duration) {
	if known := f.answerTime(); known > 0 {
		d = min(d, known)
	}
	f.noteRoundTrip(d)
}

// noteHello keeps how long the first hello of a new tunnel took.
func (f *forward) noteHello(d time.Duration) {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	f.rtt, f.onlyHello = d, true
	f.answeredAt = time.Now()
}

// answerTime is how long an answer through the tunnel takes on this line at least, as far as known. Connecting to the
// relay takes at least twice as long as the answer after it.
func (f *forward) answerTime() time.Duration {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	if f.onlyHello {
		return f.rtt / 3
	}
	return f.rtt
}

// justAnswered reports whether the tunnel proved itself so recently that asking
// again would only cost a round trip.
func (f *forward) justAnswered() bool {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	return time.Since(f.answeredAt) < freshAnswer
}

func (f *forward) forgetAnswer() {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	f.answeredAt = time.Time{}
}

func (f *forward) noteHeard() {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	f.heardAt = time.Now()
}

func (f *forward) heardSince(start time.Time) bool {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	return f.heardAt.After(start)
}

func (f *forward) roundTrip() time.Duration {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	return f.rtt
}

func (f *forward) noteDialErr(message string) {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	f.lastDialErr = message
}

func (f *forward) lastError() string {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	return f.lastDialErr
}

// forwardKey is one address of a machine, on one of its ports.
type forwardKey struct {
	token      string
	remotePort int
}

func (f *forward) key() forwardKey { return forwardKey{f.token, f.remotePort} }

func (f *forward) settled() bool {
	select {
	case <-f.ready:
		return true
	default:
		return false
	}
}

var (
	mu sync.Mutex
	// forwards holds each machine's tunnels by address: the one it connected
	// through last and, while it dials another address, the new one beside it.
	//
	// CDXC:RemotePairing 2026-11-08 WHY:
	// A machine has two addresses (Ghostex's relay first, the public relays
	// second). With one tunnel per machine, dialing the other address tore down
	// the tunnel in use, so a phone falling back from the relay to the public
	// relays always paid a cold rendezvous, even when it had been connected that
	// way moments before, and a dial on one address could cancel another still
	// connecting. The tunnel in use now stays until the new address connects; a
	// failed dial leaves it there for the fallback to reuse.
	forwards = map[string]map[forwardKey]*forward{}
	// current is the forward each machine connected through last; LastError
	// and ForwardPath report on it.
	current = map[string]*forward{}
	// retired holds the tunnels a machine moved away from while connections
	// still ran through them (retireLocked).
	retired = map[string]map[*forward]bool{}
	// moved is closed, and made again, whenever a machine's tunnel in use changes.
	moved = make(chan struct{})

	// clientKey is this phone's Easy Connect identity once UseClientKeyFile
	// loaded it; while zero, every tunnel makes a throwaway key. Guarded by mu.
	clientKey key.NodePrivate

	// machineKeys holds a machine's own key, which its tunnels dial with instead
	// of clientKey (UseMachineClientKeyFile). Guarded by mu.
	machineKeys = map[string]key.NodePrivate{}
)

// clientKeyFor is the key machine id's tunnels dial with. Callers hold mu.
func clientKeyFor(id string) key.NodePrivate {
	if k, ok := machineKeys[id]; ok {
		return k
	}
	return clientKey
}

// MachineClientKeyPublic loads the client key at path, creating it on first
// use, and returns its public key ("nodekey:…"). It changes no tunnel: the
// app registers the key with its computer first (UseMachineClientKeyFile).
func MachineClientKeyPublic(path string) (string, error) {
	loaded, err := readOrCreateClientKey(path)
	if err != nil {
		return "", err
	}
	return loaded.Public().String(), nil
}

// UseMachineClientKeyFile makes machine id's tunnels dial with the key at
// path, or with this phone's shared key when path is empty. A tunnel built
// with the other key is closed, so the next StartForward builds one with the
// key now chosen; an unchanged choice leaves the tunnel alone.
//
// CDXC:RemotePairing 2026-11-10 WHY:
// A relay delivers a key's traffic only to that key's newest connection, so a
// phone that dialed two Easy Connect computers on one relay with its one key
// starved the older tunnel for 15 to 30 s whenever the other connected
// (measured on relay-eu.ghostex.dev; separate keys never stalled). Each
// computer the app registered a key with gets its own here.
// SEE-ALSO: apps/mobile/app/src/machines/easyConnectLinkKeyState.ts,
// server/src/remote_access/paired_devices.rs (register_device_link_key).
func UseMachineClientKeyFile(id, path string) error {
	var chosen key.NodePrivate
	if path != "" {
		loaded, err := readOrCreateClientKey(path)
		if err != nil {
			return err
		}
		chosen = loaded
	}
	mu.Lock()
	defer mu.Unlock()
	previous, had := machineKeys[id]
	if path == "" {
		if !had {
			return nil
		}
		delete(machineKeys, id)
	} else {
		if had && previous.Equal(chosen) {
			return nil
		}
		machineKeys[id] = chosen
	}
	log.Printf("tailcat[%s]: dials with %s from now on", id, map[bool]string{true: "its own key", false: "the shared key"}[path != ""])
	stopMachineLocked(id)
	return nil
}

// UseClientKeyFile loads this phone's Easy Connect client key from path,
// creating it on first use, makes every later tunnel use it, and returns its
// public key ("nodekey:…").
//
// CDXC:RemotePairing 2026-10-25 DECISION:
// User (security audit, Q4 "per-device tokens and a tunnel allow-list"): the
// phone keeps one client key for good and sends its public half when it pairs,
// so the computer can list it and, with "Only paired devices can connect" on,
// refuse every key it has not listed, including a removed phone's. Until then
// each tunnel made a throwaway key, which no allow-list could ever name. The
// key file lives in the app's private storage; a reinstalled app makes a new
// key and must pair again, as it must for its SSH key.
func UseClientKeyFile(path string) (string, error) {
	mu.Lock()
	defer mu.Unlock()
	if !clientKey.IsZero() {
		return clientKey.Public().String(), nil
	}
	loaded, err := readOrCreateClientKey(path)
	if err != nil {
		return "", err
	}
	clientKey = loaded
	log.Printf("tailcat: client key loaded")
	useRelayFile(filepath.Join(filepath.Dir(path), "tailcat-relays.json"))
	return clientKey.Public().String(), nil
}

func readOrCreateClientKey(path string) (key.NodePrivate, error) {
	var loaded key.NodePrivate
	text, err := os.ReadFile(path)
	if err == nil {
		if err := loaded.UnmarshalText([]byte(strings.TrimSpace(string(text)))); err != nil {
			return key.NodePrivate{}, fmt.Errorf("tailcat client key file %s is unreadable: %w", path, err)
		}
		return loaded, nil
	}
	if !errors.Is(err, os.ErrNotExist) {
		return key.NodePrivate{}, err
	}
	fresh := key.NewNode()
	encoded, err := fresh.MarshalText()
	if err != nil {
		return key.NodePrivate{}, err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return key.NodePrivate{}, err
	}
	partial := path + ".partial"
	if err := os.WriteFile(partial, encoded, 0o600); err != nil {
		return key.NodePrivate{}, err
	}
	if err := os.Rename(partial, path); err != nil {
		return key.NodePrivate{}, err
	}
	return fresh, nil
}

// StartForward ensures a loopback listener that forwards every accepted
// connection to remotePort on the tailcat peer identified by token, and
// returns the listener's local port. id keys the forward (one per machine):
// calling again with the same id, token, and remotePort reuses the existing
// tunnel when it still answers, so reconnects skip the rendezvous.
// A changed token or remotePort for the same id replaces the forward.
//
// Before returning, the peer is checked so an unreachable machine, a stale
// token, a failed DERP map fetch, or a tunnel that died while the app was
// suspended surfaces here as a real error (or a rebuilt tunnel) instead of
// silently resetting the SSH client's TCP connection later.
func StartForward(id, token string, remotePort int) (int, error) {
	d := NewDial(id)
	d.AddAddress(token)
	return d.Start(remotePort)
}

// OpenPort returns one more loopback port, which leads through machine id's
// tunnel to another port of the same computer. It waits for a tunnel that is
// still connecting and fails when there is none. The port closes with the tunnel.
//
// CDXC:RemotePairing 2026-12-27 WHY:
// The app asks gxserver for its session list and chats through the tunnel itself, instead of first signing in over SSH and forwarding the port there, which cost a start about two seconds. StartForward cannot serve that second port: each of its forwards is a tunnel of its own with the machine's key, and a relay delivers a key's traffic only to that key's newest connection, so the two would starve each other. The computer's Easy Connect address serves the port already (pairing uses it), and gxserver asks for the phone's token there as it does over SSH.
// SEE-ALSO: server/src/tailcat/types.rs (the ports an address serves)
func OpenPort(id string, remotePort int) (int, error) {
	if remotePort < 1 || remotePort > 65535 {
		return 0, fmt.Errorf("remote port %d is out of range", remotePort)
	}
	f, err := awaitTunnel(id)
	if err != nil {
		return 0, err
	}
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	mu.Lock()
	select {
	case <-f.closed:
		mu.Unlock()
		_ = listener.Close()
		return 0, errors.New("tailcat: the tunnel closed")
	default:
	}
	// A new one each time, as StartForward's: iOS takes a suspended app's idle listeners away.
	old := f.extra[remotePort]
	if f.extra == nil {
		f.extra = map[int]net.Listener{}
	}
	f.extra[remotePort] = listener
	mu.Unlock()
	if old != nil {
		time.AfterFunc(retiredListenerGrace, func() { _ = old.Close() })
	}
	go acceptLoop(f, listener, remotePort)
	port := listener.Addr().(*net.TCPAddr).Port
	log.Printf("tailcat[%s]: forwarding 127.0.0.1:%d -> peer:%d on the same tunnel", id, port, remotePort)
	return port, nil
}

// awaitTunnel returns the tunnel machine id uses, or the one it is moving to once that is up. While several addresses
// are dialled it is whichever connects, so an address that never answers holds nobody up.
func awaitTunnel(id string) (*forward, error) {
	err := errors.New("tailcat: no tunnel to this machine")
	for {
		mu.Lock()
		f := current[id]
		for _, other := range forwards[id] {
			// One still connecting is what the machine moves to, when it was asked for after the one in use.
			if f == nil || (!other.settled() && other.asked > f.chosen) {
				f = other
			}
		}
		changed := moved
		mu.Unlock()
		if f == nil {
			return nil, err
		}
		select {
		case <-f.ready:
			if f.readyErr == nil {
				return f, nil
			}
			// It left the registry before it counted as ready, so the next look finds another one or none.
			err = f.readyErr
		case <-changed:
		}
	}
}

// rendezvous performs a fresh client's cold start: the DERP map fetch, the
// relay connection, and the meow handshake that registers it with the peer.
// It runs outside the registry lock because it blocks for seconds.
func rendezvous(f *forward) error {
	start := time.Now()
	ctx, cancel := context.WithTimeout(f.ctx, reachabilityTimeout)
	defer cancel()
	type answer struct {
		took time.Duration
		err  error
	}
	answers := make(chan answer, 1)
	hello := func() {
		said := time.Now()
		_, err := f.client.Ping(ctx)
		select {
		case answers <- answer{time.Since(said), err}:
		case <-ctx.Done():
		}
	}
	go hello()
	go beginSession(ctx, f.client)
	running, said := 1, 1
	again := time.NewTimer(helloEvery[0])
	defer again.Stop()
	var lastErr error
	for {
		select {
		case a := <-answers:
			running--
			if a.err == nil {
				f.noteHello(a.took)
				f.awaitSession()
				log.Printf("tailcat[%s]: peer reachable in %v", f.id, elapsed(start))
				return nil
			}
			lastErr = a.err
			// tailcat ends each hello after 10 s, which counts as a slow relay
			// worth another; anything else is a broken setup.
			if ctx.Err() == nil && !errors.Is(a.err, context.DeadlineExceeded) {
				log.Printf("tailcat[%s]: peer unreachable after %v: %v", f.id, elapsed(start), a.err)
				return fmt.Errorf("tailcat: cannot reach paired machine: %w", a.err)
			}
		case <-again.C:
			if running < maxHellos {
				running++
				go hello()
			}
			said++
			again.Reset(helloEvery[min(said, len(helloEvery))-1])
		case <-ctx.Done():
			if f.ctx.Err() != nil {
				log.Printf("tailcat[%s]: tunnel stopped while connecting, after %v", f.id, elapsed(start))
				return fmt.Errorf("tailcat: the tunnel was stopped while it was connecting: %w", f.ctx.Err())
			}
			// Perhaps the relay moved and another machine answers at its old address.
			forgetRelay(f.token)
			if lastErr == nil {
				lastErr = ctx.Err()
			}
			log.Printf("tailcat[%s]: peer unreachable after %v: %v", f.id, elapsed(start), lastErr)
			return fmt.Errorf("tailcat: cannot reach paired machine: %w", lastErr)
		}
	}
}

// maxHellos bounds the hellos waiting for an answer at one time. Each says
// itself again every second, so more would only fill a slow link.
const maxHellos = 4

// pathOf names the path a disco ping answered over. The endpoint is never kept
// or logged: only whether it is on the LAN or the internet.
func pathOf(token, endpoint string, latencySeconds float64) linkPath {
	p := linkPath{Path: "relay", Relay: relayName(token), LatencyMs: int(latencySeconds * 1000)}
	if endpoint == "" {
		return p
	}
	p.Path = "direct"
	p.Route = "internet"
	if ap, err := netip.ParseAddrPort(endpoint); err == nil {
		addr := ap.Addr()
		if addr.IsPrivate() || addr.IsLinkLocalUnicast() || addr.IsLoopback() {
			p.Route = "lan"
		}
	}
	return p
}

func (p linkPath) describe() string {
	if p.Path == "direct" {
		return fmt.Sprintf("direct (%s), relay %s", p.Route, p.Relay)
	}
	return "via relay " + p.Relay
}

// relayName is the relay an address meets on: its first embedded relay node's
// hostname, or the public region's number.
func relayName(token string) string {
	ci, err := tailcat.ParseAddr(tailcat.Addr(token))
	if err != nil {
		return "unknown"
	}
	for _, region := range ci.Region {
		if region == nil {
			continue
		}
		for _, node := range region.Nodes {
			if node != nil && node.HostName != "" {
				return node.HostName
			}
		}
	}
	if ci.RegionID != 0 {
		return fmt.Sprintf("region %d", ci.RegionID)
	}
	return "unknown"
}

// pathChecks spaces the checks after a fresh rendezvous: a direct path usually
// wins within a few seconds of the first traffic, or never.
var pathChecks = []time.Duration{3 * time.Second, 5 * time.Second, 10 * time.Second}

// reportLinkPath checks a fresh tunnel's path a few times and logs the outcome
// once, so every Easy Connect link leaves one "link direct" or "link stayed on
// the relay" line in the device log.
//
// CDXC:RemotePairing 2026-11-06 DECISION:
// User (Q1491, "build and measure together"): the phone records whether each
// Easy Connect link went direct or stayed relayed, and which relay, beside
// gxserver's own count (server/src/tailcat/link_log.rs), and shows it on the
// connection details as "Direct" or "Via relay". It ships with the next store
// build: the over-the-air bundle only reads it when the app has ForwardPath.
func reportLinkPath(f *forward) {
	var p linkPath
	for _, wait := range pathChecks {
		select {
		case <-f.closed:
			return
		case <-time.After(wait):
		}
		ctx, cancel := context.WithTimeout(f.ctx, pathPingTimeout)
		res, err := f.client.DiscoPing(ctx)
		cancel()
		if err != nil {
			continue
		}
		p = pathOf(f.token, res.Endpoint, res.LatencySeconds)
		f.notePath(p)
		if p.Path == "direct" {
			break
		}
	}
	if p.Path == "" {
		log.Printf("tailcat[%s]: link path unknown: no disco ping answered", f.id)
		return
	}
	if p.Path == "direct" {
		log.Printf("tailcat[%s]: link %s", f.id, p.describe())
	} else {
		log.Printf("tailcat[%s]: link stayed on the relay %s", f.id, p.Relay)
	}
}

// ForwardPath returns the machine's tunnel path as JSON ({"path":"direct"|"relay",
// "route":"lan"|"internet","relay":"<host>","latencyMs":N}), or the empty string
// when no forward exists or it has not been checked yet.
func ForwardPath(id string) string {
	mu.Lock()
	f := current[id]
	mu.Unlock()
	if f == nil {
		return ""
	}
	p := f.currentPath()
	if p.Path == "" {
		return ""
	}
	encoded, err := json.Marshal(p)
	if err != nil {
		return ""
	}
	return string(encoded)
}

// StopForward closes the machine's listener, its tunnel, and every in-flight
// connection. Dials that have not ended go too: one that found its tunnel
// stopped would build another, which nobody would know of.
func StopForward(id string) {
	mu.Lock()
	defer mu.Unlock()
	for d := range dials[id] {
		d.cancel()
	}
	if len(forwards[id]) > 0 {
		log.Printf("tailcat[%s]: StopForward", id)
	}
	stopMachineLocked(id)
}

// stopMachineLocked closes every tunnel of a machine. Callers hold mu.
func stopMachineLocked(id string) {
	for _, f := range forwards[id] {
		stopLocked(f)
	}
	for f := range retired[id] {
		closeRetiredLocked(f)
	}
}

// StopAll tears down every forward. The app calls this when connectivity is
// globally reset.
func StopAll() {
	mu.Lock()
	defer mu.Unlock()
	log.Printf("tailcat: StopAll (%d machines)", len(forwards))
	for id := range forwards {
		stopMachineLocked(id)
	}
	for id := range retired {
		stopMachineLocked(id)
	}
}

// LastError returns the most recent dial failure recorded for the machine's
// forward, or the empty string when the last dial succeeded, no connection has
// been dialed yet, or no forward exists for id. The platform SSH layers read it
// after a transport failure so the user sees the tunnel's own error instead of
// the bare TCP reset the closed loopback connection produces.
func LastError(id string) string {
	mu.Lock()
	f := current[id]
	mu.Unlock()
	if f == nil {
		return ""
	}
	return f.lastError()
}

// Ping establishes (or reuses) a tunnel to the peer and returns the relay
// round-trip latency in milliseconds. It is the "Test connection" primitive:
// it proves the token is valid and the peer is reachable without needing SSH.
func Ping(token string, timeoutMs int) (int, error) {
	token = strings.TrimSpace(token)
	if token == "" {
		return 0, errors.New("tailcat token is empty")
	}
	if timeoutMs <= 0 {
		timeoutMs = 15000
	}
	mu.Lock()
	client := &tailcat.Client{Server: tailcat.Addr(token), Key: clientKey}
	mu.Unlock()
	defer client.Close()
	ctx, cancel := context.WithTimeout(context.Background(), time.Duration(timeoutMs)*time.Millisecond)
	defer cancel()
	result, err := client.Ping(ctx)
	if err != nil {
		return 0, err
	}
	return int(result.Latency / time.Millisecond), nil
}

// ensureForward returns the machine's forward for this address and port
// (creating it, beside the tunnel in use when that one is for another
// address) together with a fresh local port. reused reports whether the
// forward existed before this call, so the caller knows whether it needs the
// cold rendezvous, or the reuse probe once the forward has settled.
//
// CDXC:RemotePairing 2026-10-20 WHY:
// A reused forward gets a fresh loopback listener on every call, and the replaced one keeps accepting for retiredListenerGrace so a concurrent caller handed its port can still dial it. iOS reclaims a suspended app's idle listening sockets (developer.apple.com/forums/thread/85038: clients then get ECONNREFUSED) while the tunnel comes back and answers the reuse probe, so handing out the old port made every reconnect after a long stay in the background fail with "SSH refused the connection" until the app was killed. A reclaimed listener cannot be detected instead: Go keeps it non-blocking, and XNU answers accept on a defunct non-blocking listener with EWOULDBLOCK and never fires its kqueue read filter, so the accept loop stays parked (and Close still returns at once). Only the tunnel's rendezvous is worth reusing.
func ensureForward(d *Dial, token string, remotePort int) (f *forward, port int, reused bool, err error) {
	id := d.id
	mu.Lock()
	defer mu.Unlock()
	// Under the lock StopForward holds, so no tunnel is built after it.
	if d.ctx.Err() != nil {
		return nil, 0, false, errCalledOff
	}
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return nil, 0, false, err
	}
	port = listener.Addr().(*net.TCPAddr).Port
	k := forwardKey{token, remotePort}
	if existing := forwards[id][k]; existing != nil {
		old := existing.listener
		existing.listener = listener
		existing.waiters++
		existing.asked = max(existing.asked, d.turn)
		go acceptLoop(existing, listener, remotePort)
		time.AfterFunc(retiredListenerGrace, func() { _ = old.Close() })
		return existing, port, true, nil
	}
	// Beside the new address the machine keeps the tunnel it connected through
	// last and any still connecting; an older settled one goes.
	for _, other := range forwards[id] {
		if other != current[id] && other.settled() && !other.staysBeside(token) {
			retireLocked(other, token)
		}
	}
	if len(forwards[id]) > 0 {
		log.Printf("tailcat[%s]: dialing another address; the tunnel in use stays until it connects", id)
	}
	ctx, cancel := context.WithCancel(context.Background())
	f = &forward{
		id:         id,
		token:      token,
		remotePort: remotePort,
		listener:   listener,
		client:     newTunnel(id, token, clientKeyFor(id)),
		closed:     make(chan struct{}),
		ctx:        ctx,
		cancel:     cancel,
		ready:      make(chan struct{}),
		waiters:    1,
		asked:      d.turn,
	}
	if forwards[id] == nil {
		forwards[id] = map[forwardKey]*forward{}
	}
	forwards[id][k] = f
	go acceptLoop(f, listener, remotePort)
	return f, port, false, nil
}

// connected makes f the machine's tunnel in use and closes the machine's other
// settled tunnels, which a later dial no longer needs. One still connecting
// is left to finish.
//
// CDXC:RemotePairing 2026-12-31 WHY:
// The app starts the first address on its own and then dials all of them. When the first one answered long after another had won, it became the tunnel in use, and the one carrying the SSH connection was closed 30 s later. So a dial does not take over from one that was asked for after it: connected reports false, and its tunnel goes.
func connected(d *Dial, f *forward) bool {
	id := d.id
	mu.Lock()
	defer mu.Unlock()
	used := current[id]
	overtaken := used != nil && used != f && used.chosen > d.turn
	if forwards[id][f.key()] != f {
		return !overtaken
	}
	if overtaken {
		retireLocked(f, used.token)
		return false
	}
	f.chosen = max(f.chosen, d.turn)
	useLocked(f)
	for _, other := range forwards[id] {
		if other != f && other.settled() && !other.staysBeside(f.token) {
			retireLocked(other, f.token)
		}
	}
	return true
}

// useLocked makes f its machine's tunnel in use.
func useLocked(f *forward) {
	current[f.id] = f
	close(moved)
	moved = make(chan struct{})
}

// staysBeside reports whether f still carries the machine's SSH connection and
// a tunnel to address leaves it alone. Callers hold mu.
//
// CDXC:RemotePairing 2026-12-31 WHY:
// The app dials beside a connection that does not answer and keeps the old one when it speaks up after all. The dial may have come through over another relay by then, and the tunnel under the connection that stayed was closed 30 s later. Which of the two goes is known only once one of the SSH connections ends (sshEndedLocked).
func (f *forward) staysBeside(address string) bool {
	return f.ssh > 0 && relayName(f.token) != relayName(address)
}

func (f *forward) carriesSSH() bool {
	mu.Lock()
	defer mu.Unlock()
	return f.ssh > 0
}

// sshEndedLocked follows the end of f's last SSH connection: the machine's
// tunnel is the one that still carries one, and f goes unless it is in use.
func sshEndedLocked(f *forward) {
	if forwards[f.id][f.key()] != f {
		return
	}
	used := current[f.id]
	for _, other := range forwards[f.id] {
		if other != f && other.ssh > 0 && (used == f || used == nil || other.chosen > used.chosen) {
			used = other
		}
	}
	if used == nil || used == f {
		return
	}
	if current[f.id] != used {
		useLocked(used)
	}
	retireLocked(f, used.token)
}

// forwardLogf attributes the tailcat library's own log lines to one machine.
func forwardLogf(id string) func(format string, args ...any) {
	prefix := "tailcat[" + id + "]: "
	return func(format string, args ...any) {
		log.Printf(prefix+format, args...)
	}
}

// stopForwardIf tears down f only while it is still the machine's forward for
// its address, so a failed validation cannot close one another caller
// replaced in the meantime.
func stopForwardIf(id string, f *forward) {
	mu.Lock()
	defer mu.Unlock()
	if forwards[id][f.key()] == f {
		stopLocked(f)
	}
}

func stopLocked(f *forward) {
	if !forgetLocked(f) {
		return
	}
	f.close()
}

// forgetLocked takes f out of the registry, so no later dial finds it.
func forgetLocked(f *forward) bool {
	byAddress := forwards[f.id]
	if byAddress[f.key()] != f {
		return false
	}
	delete(byAddress, f.key())
	if len(byAddress) == 0 {
		delete(forwards, f.id)
	}
	if current[f.id] == f {
		delete(current, f.id)
	}
	return true
}

// retireLocked lets go of a tunnel the machine moved away from. One that still
// carries connections stays until they end, for retiredTunnelGrace at most: a
// connection dialled beside the one in use takes over only once it is up. On
// the relay of the address that replaces it, it goes at once, because the two
// would starve each other there.
func retireLocked(f *forward, replacedBy string) {
	if !forgetLocked(f) {
		return
	}
	if f.conns == 0 || relayName(f.token) == relayName(replacedBy) {
		f.close()
		return
	}
	if retired[f.id] == nil {
		retired[f.id] = map[*forward]bool{}
	}
	retired[f.id][f] = true
	time.AfterFunc(retiredTunnelGrace, func() {
		mu.Lock()
		defer mu.Unlock()
		closeRetiredLocked(f)
	})
}

func closeRetiredLocked(f *forward) {
	if !retired[f.id][f] {
		return
	}
	delete(retired[f.id], f)
	if len(retired[f.id]) == 0 {
		delete(retired, f.id)
	}
	f.close()
}

// connEnded counts a connection through f out and closes a retired tunnel after
// its last one.
func (f *forward) connEnded(isSSH bool) {
	mu.Lock()
	defer mu.Unlock()
	f.conns--
	if f.conns == 0 {
		closeRetiredLocked(f)
	}
	if isSSH {
		f.ssh--
		if f.ssh == 0 {
			sshEndedLocked(f)
		}
	}
}

// close ends the tunnel. Callers hold mu and took it out of the registry.
func (f *forward) close() {
	f.cancel()
	close(f.closed)
	_ = f.listener.Close()
	for _, listener := range f.extra {
		_ = listener.Close()
	}
	// CDXC:RemotePairing 2026-09-14 WHY:
	// A dead tunnel's WireGuard teardown must not hold the registry lock and block reconnects to every computer.
	go f.client.Close()
}

func elapsed(start time.Time) time.Duration {
	return time.Since(start).Round(time.Millisecond)
}

func acceptLoop(f *forward, listener net.Listener, remotePort int) {
	for {
		conn, err := listener.Accept()
		if err != nil {
			return
		}
		go serveConn(f, conn, remotePort)
	}
}

func serveConn(f *forward, local net.Conn, remotePort int) {
	// The first dial on a fresh client performs DERP rendezvous and can take
	// several seconds; later dials reuse the established tunnel and are fast.
	start := time.Now()
	isSSH := remotePort == f.remotePort
	mu.Lock()
	f.conns++
	if isSSH {
		f.ssh++
	}
	mu.Unlock()
	defer f.connEnded(isSSH)
	ctx, cancel := context.WithTimeout(f.ctx, dialTimeout)
	defer cancel()
	remote, err := f.dial(ctx, uint16(remotePort))
	if err != nil {
		// Closing the accepted connection is all the SSH client can observe, so
		// the real cause must be logged and kept for LastError; otherwise the
		// user only ever sees "Connection reset".
		detail := fmt.Sprintf("dial peer port %d failed after %v: %v", remotePort, elapsed(start), err)
		log.Printf("tailcat[%s]: %s", f.id, detail)
		// LastError explains the SSH connection, which is what the forward itself carries.
		if remotePort == f.remotePort {
			f.noteDialErr(detail)
		}
		_ = local.Close()
		return
	}
	log.Printf("tailcat[%s]: dialed peer port %d in %v", f.id, remotePort, elapsed(start))
	if remotePort == f.remotePort {
		f.noteDialErr("")
	}
	// Tear both ends down when the forward stops so no pump outlives StopForward.
	done := make(chan struct{})
	defer close(done)
	go func() {
		select {
		case <-f.closed:
			_ = local.Close()
			_ = remote.Close()
		case <-done:
		}
	}()
	tailcat.ProxyConns(heardConn{local, f.noteHeard}, remote)
}

// heardConn is the phone's end of a connection: what is written to it came
// through the tunnel. The other end stays as it is, because ProxyConns closes
// the library's own type in a way of its own.
type heardConn struct {
	net.Conn
	heard func()
}

func (c heardConn) Write(b []byte) (int, error) {
	c.heard()
	return c.Conn.Write(b)
}

func (c heardConn) CloseWrite() error {
	if half, ok := c.Conn.(interface{ CloseWrite() error }); ok {
		return half.CloseWrite()
	}
	return c.Close()
}
