package tailcatbridge

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"reflect"

	"gvisor.dev/gvisor/pkg/tcpip"
	"gvisor.dev/gvisor/pkg/tcpip/adapters/gonet"
	"gvisor.dev/gvisor/pkg/tcpip/network/ipv6"
	"gvisor.dev/gvisor/pkg/tcpip/stack"
	"gvisor.dev/gvisor/pkg/tcpip/transport/tcp"
	"gvisor.dev/gvisor/pkg/waiter"
	"tailscale.com/wgengine/netstack"
)

const (
	// innerPacket is the largest packet a connection puts into a tunnel. WireGuard, UDP and IP add 60 bytes on IPv4 and
	// 80 on IPv6, so nothing outside is larger than 1280 bytes, which every IPv6 network has to carry.
	innerPacket = 1200
	ipv6Header  = 40
	tcpHeader   = 20
	// tunnelNIC is the network card of the library's TCP stack (nicID in tailscale.com/wgengine/netstack).
	tunnelNIC = 1
)

// tooBig is what a router would say about a packet larger than it can pass on.
type tooBig struct{ largest uint32 }

func (tooBig) Origin() tcpip.SockErrOrigin    { return tcpip.SockExtErrorOriginLocal }
func (tooBig) Type() uint8                    { return 0 }
func (tooBig) Code() uint8                    { return 0 }
func (e tooBig) Info() uint32                 { return e.largest }
func (tooBig) Kind() stack.TransportErrorKind { return stack.PacketTooBigTransportError }

// DialTCPPort connects to a port of the computer with packets that get through everywhere.
//
// CDXC:RemotePairing 2026-12-31 WHY:
// The tunnel library fills packets up to 1280 bytes and wraps 60 to 80 more around them. Some networks (hotels, mobile providers, another VPN) lose packets above 1280 and tell nobody. The library's own checks are small, so they got through and it chose the direct path, in which every full packet then vanished: the SSH sign-in never came to an end. Its packet size cannot go below 1280, IPv6's minimum, so each connection asks the computer for smaller segments and keeps its own as small. That needs no search for the right size and costs about 1% more bytes.
func (t clientTunnel) DialTCPPort(ctx context.Context, port uint16) (net.Conn, error) {
	ipstack, computer := t.stack()
	if ipstack == nil {
		return t.Client.DialTCPPort(ctx, port)
	}
	var wq waiter.Queue
	ep, problem := ipstack.NewEndpoint(tcp.ProtocolNumber, ipv6.ProtocolNumber, &wq)
	if problem != nil {
		return nil, errors.New(problem.String())
	}
	if problem := ep.SetSockOptInt(tcpip.MaxSegOption, innerPacket-ipv6Header-tcpHeader); problem != nil {
		ep.Close()
		return nil, errors.New(problem.String())
	}
	entry, connected := waiter.NewChannelEntry(waiter.WritableEvents)
	wq.EventRegister(&entry)
	defer wq.EventUnregister(&entry)
	problem = ep.Connect(tcpip.FullAddress{NIC: tunnelNIC, Addr: tcpip.AddrFromSlice(computer.AsSlice()), Port: port})
	if _, started := problem.(*tcpip.ErrConnectStarted); started {
		select {
		case <-ctx.Done():
			ep.Close()
			return nil, ctx.Err()
		case <-connected:
		}
		problem = ep.LastError()
	}
	if problem != nil {
		ep.Close()
		return nil, fmt.Errorf("connect tcp port %d: %s", port, problem)
	}
	// Its own segments: a connection takes the size of the route it is told about.
	if own, ok := ep.(interface {
		HandleError(stack.TransportError, *stack.PacketBuffer)
	}); ok {
		own.HandleError(tooBig{innerPacket - ipv6Header}, nil)
	}
	return gonet.NewTCPConn(&wq, ep), nil
}

// stack is the TCP stack inside the tunnel and the computer's address there; nil when they cannot be reached or the
// computer has not answered the hello yet, which the library's own dial then sees to.
func (t clientTunnel) stack() (*stack.Stack, netip.Addr) {
	client := reflect.ValueOf(t.Client)
	sys := t.system()
	address := field[netip.Addr](client, "serverAddr")
	if sys == nil || address == nil || !address.IsValid() || !t.greeted() {
		return nil, netip.Addr{}
	}
	inside, ok := sys.Netstack.GetOK()
	if !ok {
		return nil, netip.Addr{}
	}
	impl, ok := inside.(*netstack.Impl)
	if !ok {
		return nil, netip.Addr{}
	}
	ipstack := field[*stack.Stack](reflect.ValueOf(impl), "ipstack")
	if ipstack == nil {
		return nil, netip.Addr{}
	}
	return *ipstack, *address
}
