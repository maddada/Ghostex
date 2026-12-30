#!/usr/bin/env python3
"""Stand-in for the feedback service, only on 127.0.0.1. Keeps every report as a file.
receiver.py <port> <folder>; <folder>/mode: ok | refuse | busy | hang | page"""
import http.server, json, os, socketserver, sys, time, threading
port, folder = int(sys.argv[1]), sys.argv[2]
os.makedirs(folder, exist_ok=True)
lock, count = threading.Lock(), [0]
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def answer(self, status, body, kind="application/json"):
        data = body.encode()
        self.send_response(status); self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data))); self.end_headers(); self.wfile.write(data)
    def do_GET(self): self.answer(200, json.dumps({"ok": True}))
    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        try: mode = open(os.path.join(folder, "mode")).read().strip()
        except OSError: mode = "ok"
        with lock: count[0] += 1; n = count[0]
        try: body = json.loads(raw)
        except ValueError: body = {"unreadable": len(raw)}
        for i, image in enumerate(body.get("images") or []):
            if isinstance(image, dict) and "dataBase64" in image: image["dataBase64"] = f"<{len(image['dataBase64'])} characters>"
        with open(os.path.join(folder, f"{n:03}-{mode}.json"), "w") as f:
            json.dump({"at": time.time(), "path": self.path, "key": bool(self.headers.get("X-Ghostex-App-Key")), "body": body}, f, indent=1, ensure_ascii=False)
        if mode == "refuse": return self.answer(400, json.dumps({"error": {"message": "title is too short"}}))
        if mode == "busy": return self.answer(503, json.dumps({"error": {"message": "try later"}}))
        if mode == "page": return self.answer(200, "<html>Sign in to this network</html>", "text/html")
        if mode == "hang": time.sleep(600)
        self.answer(201, json.dumps({"issueNumber": 90000 + n, "issueUrl": f"https://github.com/maddada/Ghostex/issues/{90000 + n}", "followUpToken": f"stand-in-{n}"}))
class Server(http.server.ThreadingHTTPServer):
    # HTTPServer looks up its own name before it listens, which can take long right after the Mac's name service restarted
    def server_bind(self): socketserver.TCPServer.server_bind(self); self.server_name, self.server_port = self.server_address[:2]
Server(("127.0.0.1", port), H).serve_forever()
