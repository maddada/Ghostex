"""capture.py <device> [port ...]: one line for each packet the device sends or receives, never what is in it: the time in ms since 1970, the
direction, protocol, both addresses, the packet's length, and for TCP its flags, sequence number, acknowledgement and bytes of data.
Linux shows a packet that goes out only after the cable's delay on that device (`tc netem`)."""
import socket, struct, sys

device, ports = sys.argv[1], {int(one) for one in sys.argv[2:]}
SO_TIMESTAMPNS, OUTGOING = 35, 4
tap = socket.socket(socket.AF_PACKET, socket.SOCK_DGRAM, socket.htons(3))
tap.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 8 << 20)
tap.setsockopt(socket.SOL_SOCKET, SO_TIMESTAMPNS, 1)
tap.bind((device, 0))
print('ms_since_1970\tway\tprotocol\tfrom\tto\tlength\ttcp_flags\tseq\tack\tdata', flush=True)
while True:
    ip, extra, _, address = tap.recvmsg(128, 256)
    out = address[2] == OUTGOING
    # The loopback shows each packet twice.
    if len(ip) < 20 or address[1] != 0x0800 or (device == 'lo' and out):
        continue
    stamp = next((struct.unpack('qq', data[:16]) for level, kind, data in extra if level == socket.SOL_SOCKET and kind == SO_TIMESTAMPNS), (0, 0))
    head, length, protocol = (ip[0] & 15) * 4, struct.unpack('!H', ip[2:4])[0], ip[9]
    names, rest = [socket.inet_ntoa(ip[12:16]), socket.inet_ntoa(ip[16:20])], ip[head:]
    more = ['', '', '', '']
    if protocol in (6, 17) and len(rest) >= 8:
        numbers = struct.unpack('!HH', rest[:4])
        if ports and not ports & set(numbers):
            continue
        names = [f'{name}:{number}' for name, number in zip(names, numbers)]
        if protocol == 6 and len(rest) >= 20:
            seq, ack = struct.unpack('!II', rest[4:12])
            flags = ''.join(letter for bit, letter in ((2, 'S'), (16, 'A'), (8, 'P'), (1, 'F'), (4, 'R')) if rest[13] & bit)
            more = [flags, seq, ack, length - head - (rest[12] >> 4) * 4]
        elif protocol == 17:
            more[3] = length - head - 8
    elif ports:
        continue
    print(f'{stamp[0] * 1000 + stamp[1] / 1e6:.3f}', 'out' if out else 'in', {1: 'icmp', 6: 'tcp', 17: 'udp'}.get(protocol, protocol), *names, length, *more, sep='\t', flush=True)
