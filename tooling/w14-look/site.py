# site.py <port> <folder> <results file>   serves the folder with byte ranges (jumping in a video needs them); POST /result appends a line
import http.server, os, re, sys
root, out = sys.argv[2], sys.argv[3]
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, *a): pass
    def do_POST(self):
        open(out, 'ab').write(self.rfile.read(int(self.headers['content-length'])) + b'\n'); self.send_response(204); self.end_headers()
    def do_GET(self):
        f = os.path.join(root, os.path.basename(self.path.split('?')[0]) or 'index.html')
        if not os.path.isfile(f): self.send_response(404); self.send_header('content-length', '0'); self.end_headers(); return
        b = open(f, 'rb').read(); m = re.match(r'bytes=(\d+)-(\d*)', self.headers.get('range', '')); a, z = (int(m[1]), int(m[2] or len(b) - 1)) if m else (0, len(b) - 1); z = min(z, len(b) - 1)
        self.send_response(206 if m else 200); self.send_header('content-type', 'video/mp4' if f.endswith('.mp4') else 'text/html; charset=utf-8'); self.send_header('accept-ranges', 'bytes')
        if m: self.send_header('content-range', f'bytes {a}-{z}/{len(b)}')
        self.send_header('content-length', str(z - a + 1)); self.end_headers()
        try: self.wfile.write(b[a:z + 1])
        except OSError: pass
http.server.ThreadingHTTPServer(('127.0.0.1', int(sys.argv[1])), H).serve_forever()
