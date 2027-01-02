package tailcatbridge

import (
	"context"
	"errors"
	"io"
	"net/netip"
	"reflect"
	"sync"
	"sync/atomic"
	"time"
	"unsafe"

	"github.com/tailscale/tailcat"
	"github.com/tailscale/wireguard-go/device"
	"tailscale.com/derp/derphttp"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tailcfg"
	"tailscale.com/tsd"
	"tailscale.com/wgengine/magicsock"
)

// clientTunnel is a tailcat client whose links can be made again while it runs.
//
// CDXC:RemotePairing 2026-12-30 WHY:
// A tailcat client has no way to say "the network changed": a tunnel whose relay connection died with the Wi-Fi could only be thrown away, with every SSH connection and socket inside it, and built again. The parts that repair it in place (magicsock, the WireGuard device) sit in unexported fields, so they are reached by name here. A field that is gone after a library update makes system or wireguard return nil, the bridge then builds a new tunnel as before, and TestEngineFieldsAreThere fails first.
type clientTunnel struct {
	*tailcat.Client
	// running keeps what system found. The lock it takes for that is held for a moment by every hello too, and a tunnel
	// that could not be asked just then once passed for one whose session need not answer.
	running *atomic.Pointer[tsd.System]
}

// field returns the address of an unexported field of the struct p points to, or nil when it is not a T.
func field[T any](p reflect.Value, name string) *T {
	if p.Kind() != reflect.Pointer || p.IsNil() || p.Elem().Kind() != reflect.Struct {
		return nil
	}
	v := p.Elem().FieldByName(name)
	if !v.IsValid() || v.Type() != reflect.TypeFor[T]() {
		return nil
	}
	return (*T)(unsafe.Pointer(v.UnsafeAddr()))
}

// system is the client's running parts; nil before they exist, and while the client is still being set up.
func (t clientTunnel) system() *tsd.System {
	if sys := t.running.Load(); sys != nil {
		return sys
	}
	c := reflect.ValueOf(t.Client)
	starting := field[sync.Mutex](c, "startMu")
	if starting == nil || !starting.TryLock() {
		return nil
	}
	defer starting.Unlock()
	sys := systemOf(c)
	t.running.Store(sys)
	return sys
}

// systemOf returns the running parts of a tailcat client or server.
func systemOf(end reflect.Value) *tsd.System {
	backend := end.Elem().FieldByName("lb")
	if !backend.IsValid() {
		return nil
	}
	sys := field[tsd.System](backend, "sys")
	if sys == nil {
		return nil
	}
	if _, ok := sys.MagicSock.GetOK(); !ok {
		return nil
	}
	if _, ok := sys.Engine.GetOK(); !ok {
		return nil
	}
	return sys
}

func (t clientTunnel) wireguard() *device.Device {
	sys := t.system()
	if sys == nil {
		return nil
	}
	dev := field[*device.Device](reflect.ValueOf(sys.Engine.Get()), "wgdev")
	if dev == nil {
		return nil
	}
	return *dev
}

// SetOnline stops the relay connection and its retries while the phone has no network, and starts it again.
func (t clientTunnel) SetOnline(online bool) {
	if sys := t.system(); sys != nil {
		sys.MagicSock.Get().SetNetworkUp(online)
	}
}

// Relink makes the tunnel's relay connection and UDP sockets again. The WireGuard session and what runs through it
// stay. It reports whether it could.
func (t clientTunnel) Relink() bool {
	sys := t.system()
	if sys == nil {
		return false
	}
	conn := sys.MagicSock.Get()
	conn.SetNetworkUp(true)
	dropUnsent(conn)
	_ = conn.DebugBreakDERPConns()
	conn.Rebind()
	conn.ReSTUN("ghostex-relink")
	return true
}

// dropUnsent has the relay connections open now end with their close, whatever still waits in them, and returns how many
// those are.
//
// CDXC:RemotePairing 2027-01-01 WHY:
// The system goes on delivering what a closed connection still holds. After a gap in the network that can reach the relay a moment after the new connection, and a relay sends a device's packets to whichever of its connections spoke last. Answers would then go into the old one and be lost until the phone says something again. That is read from the relay's code; no single loss was traced to it.
func dropUnsent(conn *magicsock.Conn) (dropped int) {
	c := reflect.ValueOf(conn)
	guard := field[sync.Mutex](c, "mu")
	if guard == nil {
		return 0
	}
	guard.Lock()
	defer guard.Unlock()
	relays := c.Elem().FieldByName("activeDerp")
	if !relays.IsValid() || relays.Kind() != reflect.Map || relays.Type().Elem().Kind() != reflect.Struct {
		return 0
	}
	for each := relays.MapRange(); each.Next(); {
		client := each.Value().FieldByName("c")
		if !client.IsValid() || client.Type() != reflect.TypeFor[*derphttp.Client]() || client.IsNil() {
			continue
		}
		if endsWithClose((*derphttp.Client)(client.UnsafePointer())) {
			dropped++
		}
	}
	return dropped
}

func endsWithClose(client *derphttp.Client) bool {
	c := reflect.ValueOf(client)
	guard, conn := field[sync.Mutex](c, "mu"), field[io.Closer](c, "netConn")
	if guard == nil || conn == nil {
		return false
	}
	// One that is still connecting keeps the lock for all of that time, and has nothing to send.
	for try := 0; !guard.TryLock(); try++ {
		if try == 20 {
			return false
		}
		time.Sleep(100 * time.Microsecond)
	}
	defer guard.Unlock()
	tcp, ok := (*conn).(interface{ SetLinger(sec int) error })
	return ok && tcp.SetLinger(0) == nil
}

// RelayHeard is when the relay last sent something, which says nothing about the computer behind it. The library notes the
// first message of a new relay connection at once, and later ones at most every five seconds.
func (t clientTunnel) RelayHeard() time.Time {
	sys := t.system()
	info, err := tailcat.ParseAddr(t.Server)
	if sys == nil || err != nil {
		return time.Time{}
	}
	region := info.RegionID
	if len(info.Region) > 0 && info.Region[0] != nil {
		region = info.Region[0].RegionID
	}
	health, ok := sys.HealthTracker.GetOK()
	if !ok {
		return time.Time{}
	}
	return health.GetDERPRegionReceivedTime(region)
}

// NoteNetwork makes the library read the phone's interfaces again.
func (t clientTunnel) NoteNetwork() {
	if sys := t.system(); sys != nil {
		if monitor, ok := sys.NetMon.GetOK(); ok {
			monitor.InjectEvent()
		}
	}
}

// RenewSession drops the WireGuard session, so the next packet starts a new one at once. That request can get lost:
// see renewSession.
func (t clientTunnel) RenewSession() {
	dev := t.wireguard()
	info, err := tailcat.ParseAddr(t.Server)
	if dev == nil || err != nil {
		return
	}
	if peer, ok := dev.LookupActivePeer(info.ServerPublic.NodePublic.Raw32()); ok {
		peer.ExpireCurrentKeypairs()
	}
}

// SessionSince reports whether a WireGuard session was agreed on after start; the zero time asks for any.
func (t clientTunnel) SessionSince(start time.Time) bool {
	sys := t.system()
	info, err := tailcat.ParseAddr(t.Server)
	if sys == nil || err != nil {
		return false
	}
	peer, ok := sys.Engine.Get().PeerByKey(info.ServerPublic.NodePublic)
	return ok && peer.IsValid() && peer.LastHandshake().After(start)
}

// greeted reports whether the computer ever answered the hello.
func (t clientTunnel) greeted() bool {
	up := field[atomic.Bool](reflect.ValueOf(t.Client), "upDone")
	return up != nil && up.Load()
}

var errNoSessionPing = errors.New("this tailcat library has no session ping")

// SessionPing is one round trip to the computer inside the WireGuard session.
func (t clientTunnel) SessionPing(ctx context.Context) error {
	sys := t.system()
	address := field[netip.Addr](reflect.ValueOf(t.Client), "serverAddr")
	if sys == nil || address == nil || !address.IsValid() {
		return errNoSessionPing
	}
	answered := make(chan string, 1)
	sys.Engine.Get().Ping(*address, tailcfg.PingTSMP, 0, func(r *ipnstate.PingResult) {
		select {
		case answered <- r.Err:
		default:
		}
	})
	select {
	case problem := <-answered:
		if problem != "" {
			return errors.New(problem)
		}
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}
