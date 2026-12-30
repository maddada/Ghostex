// labnet: the two things the lab's network needs that a plain Linux computer may not have.
//
//	labnet dns <address:port> <name=ip>…       answers A questions for these names, and "no such name" for the rest
//	labnet wg <interface> <listen port>        reads "private <key>" and "peer <public key> <allowed ip,…> [endpoint]" lines
//	labnet moved <interface>                   its peers are reached the way the routes go now, not the way their last packet came
//	labnet wgkey                               prints a new private key and its public key
package main

import (
	"bufio"
	"fmt"
	"log"
	"net"
	"os"
	"strconv"
	"strings"
	"time"

	"golang.org/x/net/dns/dnsmessage"
	"golang.zx2c4.com/wireguard/wgctrl"
	"golang.zx2c4.com/wireguard/wgctrl/wgtypes"
)

func must[T any](value T, err error) T {
	if err != nil {
		log.Fatalf("labnet: %v", err)
	}
	return value
}

func serveNames(address string, pairs []string) {
	names := map[string][4]byte{}
	for _, pair := range pairs {
		name, ip, _ := strings.Cut(pair, "=")
		names[strings.ToLower(name)+"."] = [4]byte(net.ParseIP(ip).To4())
	}
	socket := must(net.ListenPacket("udp4", address))
	fmt.Println("ready")
	buffer := make([]byte, 1500)
	for {
		size, from, err := socket.ReadFrom(buffer)
		if err != nil {
			log.Fatal(err)
		}
		var question dnsmessage.Message
		if question.Unpack(buffer[:size]) != nil || len(question.Questions) != 1 {
			continue
		}
		q := question.Questions[0]
		answer := dnsmessage.Message{
			Header:    dnsmessage.Header{ID: question.ID, Response: true, RecursionDesired: question.RecursionDesired, RecursionAvailable: true},
			Questions: question.Questions,
		}
		ip, known := names[strings.ToLower(q.Name.String())]
		if !known {
			answer.RCode = dnsmessage.RCodeNameError
		} else if q.Type == dnsmessage.TypeA {
			answer.Answers = []dnsmessage.Resource{{
				Header: dnsmessage.ResourceHeader{Name: q.Name, Type: q.Type, Class: q.Class, TTL: 60},
				Body:   &dnsmessage.AResource{A: ip},
			}}
		}
		if packed, err := answer.Pack(); err == nil {
			socket.WriteTo(packed, from)
		}
	}
}

func configureWireGuard(name string, port int) {
	config := wgtypes.Config{ReplacePeers: true, ListenPort: &port}
	lines := bufio.NewScanner(os.Stdin)
	for lines.Scan() {
		words := strings.Fields(lines.Text())
		if len(words) == 0 {
			continue
		}
		key := must(wgtypes.ParseKey(words[1]))
		if words[0] == "private" {
			config.PrivateKey = &key
			continue
		}
		var allowed []net.IPNet
		for _, one := range strings.Split(words[2], ",") {
			_, network, err := net.ParseCIDR(one)
			allowed = append(allowed, *must(network, err))
		}
		// Tailscale keeps its own paths open; so does this.
		keepAlive := 25 * time.Second
		peer := wgtypes.PeerConfig{PublicKey: key, AllowedIPs: allowed, PersistentKeepaliveInterval: &keepAlive}
		if len(words) > 3 {
			peer.Endpoint = must(net.ResolveUDPAddr("udp4", words[3]))
		}
		config.Peers = append(config.Peers, peer)
	}
	client := must(wgctrl.New())
	if err := client.ConfigureDevice(name, config); err != nil {
		log.Fatalf("labnet: %v", err)
	}
}

func main() {
	log.SetFlags(0)
	switch args := os.Args[1:]; {
	case len(args) >= 2 && args[0] == "dns":
		serveNames(args[1], args[2:])
	case len(args) == 3 && args[0] == "wg":
		configureWireGuard(args[1], must(strconv.Atoi(args[2])))
	case len(args) == 2 && args[0] == "moved":
		forgetPaths(args[1])
	case len(args) == 1 && args[0] == "wgkey":
		key := must(wgtypes.GeneratePrivateKey())
		fmt.Println(key, key.PublicKey())
	default:
		log.Fatal("labnet dns <address:port> <name=ip>… | wg <interface> <port> | moved <interface> | wgkey")
	}
}

// forgetPaths does what Tailscale does when the phone changes networks. The kernel's WireGuard goes on sending from the
// address its last packet came to, also when that network is gone; setting the endpoint anew makes it look again.
func forgetPaths(name string) {
	client := must(wgctrl.New())
	device := must(client.Device(name))
	var peers []wgtypes.PeerConfig
	for _, peer := range device.Peers {
		peers = append(peers, wgtypes.PeerConfig{PublicKey: peer.PublicKey, UpdateOnly: true, Endpoint: peer.Endpoint})
	}
	if err := client.ConfigureDevice(name, wgtypes.Config{Peers: peers}); err != nil {
		log.Fatalf("labnet: %v", err)
	}
}
