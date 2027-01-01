//go:build android

package tailcatbridge

import (
	"syscall"

	"tailscale.com/net/netns"
)

// relaySegment keeps the packets of a relay connection below 1280 bytes, headers included.
const relaySegment = 1200

// The relay's certificate comes in full packets, so on a network that loses those (segments.go) no relay could be
// reached either. The segment size a phone names when it connects holds for both ends. Every socket of the library
// passes through here; a UDP one refuses the setting, which is fine. iOS has no such door.
func init() {
	netns.SetAndroidProtectFunc(func(fd int) error {
		_ = syscall.SetsockoptInt(fd, syscall.IPPROTO_TCP, syscall.TCP_MAXSEG, relaySegment)
		return nil
	})
}
