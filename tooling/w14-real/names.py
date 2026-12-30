# names.py <dns port> <web port>   answers only ovens.bakery.test, as a VPN's DNS server would, and serves one page under that name
import http.server, socket, sys, threading
def dns():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind(("127.0.0.1", int(sys.argv[1])))
    while True:
        q, a = s.recvfrom(512); i = 12; name = []
        while q[i]: name.append(q[i+1:i+1+q[i]].decode()); i += q[i] + 1
        end = i + 5; known = ".".join(name).lower() == "ovens.bakery.test"; v4 = q[i+1:i+3] == b"\0\1"
        print("asked", ".".join(name), int.from_bytes(q[i+1:i+3], "big"), flush=True)
        ans = b"\xc0\x0c\0\1\0\1\0\0\0\5\0\4\x7f\0\0\1" if known and v4 else b""
        s.sendto(q[:2] + (b"\x85\x80" if known else b"\x85\x83") + b"\0\1" + (b"\0\1" if ans else b"\0\0") + b"\0\0\0\0" + q[12:end] + ans, a)
threading.Thread(target=dns, daemon=True).start()
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        b = b"<title>Ovens</title><h1 style='font:60px sans-serif'>Private bakery ovens</h1>"; self.send_response(200); self.send_header("Content-Type", "text/html"); self.end_headers(); self.wfile.write(b)
    def log_message(self, *a): pass
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[2])), H).serve_forever()
