#!/usr/bin/env python3
"""append.py <transcript> <text>: one more answer in a chat, as an agent writes it while no phone is looking."""
import json, os, sys, time

at = int(time.time() * 1000)
rows = [
    {"kind": "lifecycle", "state": "working", "turnId": f"later-{at}", "timestamp": at},
    {"kind": "message", "role": "assistant", "id": f"later-{at}:a", "text": sys.argv[2], "turnId": f"later-{at}", "timestamp": at},
    {"kind": "lifecycle", "state": "completed", "turnId": f"later-{at}", "timestamp": at},
]
with os.fdopen(os.open(sys.argv[1], os.O_WRONLY | os.O_APPEND), "w") as file:
    file.write("".join(json.dumps(row) + "\n" for row in rows))
