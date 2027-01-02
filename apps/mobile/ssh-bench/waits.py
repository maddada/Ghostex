"""Lists what a dial waits for, as seen on the wire: python3 waits.py <interface> <server port> <round trip in ms>, ended with SIGTERM.

Every line is one turn: the phone sends, and nothing more goes out until an answer came. Taken from the last connection
that was made, because a program's first ones are slowed down by its own start."""
import signal, socket, struct, sys, time

interface, port, trip = sys.argv[1], int(sys.argv[2]), float(sys.argv[3]) / 1000
raw = socket.socket(socket.AF_PACKET, socket.SOCK_RAW, socket.htons(0x0003))
raw.bind((interface, 0))
raw.settimeout(0.2)
connections, running = {}, True


def stop(*_):
    global running
    running = False


signal.signal(signal.SIGTERM, stop)
print("listening", flush=True)
while running:
    try:
        frame, address = raw.recvfrom(65535)
    except socket.timeout:
        continue
    now = time.monotonic()
    if len(frame) < 54 or frame[12:14] != b"\x08\x00" or frame[23] != 6:
        continue
    tcp = 14 + (frame[14] & 15) * 4
    source, target = struct.unpack("!HH", frame[tcp:tcp + 4])
    if port not in (source, target):
        continue
    size = struct.unpack("!H", frame[16:18])[0] - (tcp - 14) - (frame[tcp + 12] >> 4) * 4
    opens = bool(frame[tcp + 13] & 2)
    if size > 0 or opens:
        phone = target == port
        connections.setdefault(source if phone else target, []).append((now, phone, size))
if not connections:
    sys.exit("no connection was seen")
packets = max(connections.values(), key=lambda all: all[0][0])
start, turns = packets[0][0], []
for at, phone, size in packets:
    if phone and (not turns or turns[-1][2]):
        turns.append([at, 0, False, 0])
    if phone:
        turns[-1][1] += size
    elif turns:
        turns[-1][2] = True
        turns[-1][3] += size
for number, (at, sent, _, received) in enumerate(turns, 1):
    print(f"   {number:2}. at {(at - start) / trip:5.2f} round trips: the phone sends {sent} bytes and gets {received}")
