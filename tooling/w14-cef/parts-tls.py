"""parts-tls.py <port> <folder with the run's archives> <mode file> <log> <cert+key.pem>   the run's parts over https on this machine only. What isn't here is sent on to GitHub.
modes: ok | cefonly (the Browser part, 404 for the others) | gone (404) | cut (half, then closes) | stall (half, stays open) | silent (no answer) | damaged
W14's own: github404 (sent on to an address GitHub answers with a real 404, over HTTP/2) | reset (half, then the connection is torn down)"""
import http.server, pathlib, socket, ssl, struct, sys, time
port, root, mode, log, pem = int(sys.argv[1]), pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3]), sys.argv[4], sys.argv[5]
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        m = mode.read_text().strip() if mode.exists() else 'ok'; name = self.path.rsplit('/', 1)[-1]; f = next((p for p in root.rglob(name) if p.is_file()), None) if name else None
        open(log, 'a').write(f"{time.strftime('%T')} {m} {'here' if f else 'to GitHub'} {self.path}\n")
        if m == 'github404' and name: self.send_response(302); self.send_header('location', 'https://github.com/maddada/ghostex-components/releases/download/w14-there-is-no-such-part/' + name); self.send_header('content-length', '0'); self.end_headers(); return
        if not f: self.send_response(302); self.send_header('location', 'https://github.com/maddada/ghostex-components/releases/download' + self.path); self.send_header('content-length', '0'); self.end_headers(); return
        if m == 'cefonly': m = 'ok' if name.startswith('cef-') else 'gone'
        if m == 'silent': time.sleep(240); self.close_connection = True; return
        if m == 'gone': self.send_response(404); self.send_header('content-length', '0'); self.end_headers(); return
        b = bytearray(f.read_bytes())
        if m == 'damaged': b[len(b) // 2] ^= 255
        self.send_response(200); self.send_header('content-length', str(len(b))); self.end_headers()
        if m == 'reset':
            self.wfile.write(b[:len(b) // 2]); self.wfile.flush(); time.sleep(1); c = self.connection; c.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack('ii', 1, 0)); self.close_connection = True; self.rfile.close(); c.close(); c._real_close() if hasattr(c, '_real_close') else None; return
        if m in ('cut', 'stall'): self.wfile.write(b[:len(b) // 2]); self.wfile.flush(); time.sleep(240 if m == 'stall' else 0); self.close_connection = True; return
        self.wfile.write(b)
s = http.server.ThreadingHTTPServer(('127.0.0.1', port), H); c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); c.load_cert_chain(pem); s.socket = c.wrap_socket(s.socket, server_side=True); s.serve_forever()
