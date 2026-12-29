# answer.py <seconds>   waits until something answers HTTP on gxserver's port, any status; prints when (seconds since 1970)
import socket, sys, time
end = time.time() + float(sys.argv[1])
while time.time() < end:
    try:
        with socket.create_connection(('127.0.0.1', 58744), 0.5) as s:
            s.settimeout(2); s.sendall(b'GET /api/health/server HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n')
            if s.recv(12).startswith(b'HTTP/1.'): print(time.time()); sys.exit(0)
    except OSError: pass
    time.sleep(0.02)
sys.exit(1)
