#!/usr/bin/env python3
"""The computer forgets the second Easy Connect key of its phones, as after a restored backup: their first keys stay. Written
while gxserver is stopped. Answers how many keys it took out."""
import os, sqlite3

db = sqlite3.connect("file:" + os.path.expanduser("~/.local/state/ghostex/gxserver/state.db") + "?mode=rw", uri=True)
first = {key for (key,) in db.execute("SELECT tailcatClientKey FROM remote_paired_devices") if key}
listed = [key for key in db.execute("SELECT allowedClientKeysCsv FROM tailcat_state").fetchone()[0].split(",") if key]
db.execute("UPDATE tailcat_state SET allowedClientKeysCsv = ?", (",".join(key for key in listed if key in first),))
db.commit()
print(sum(key not in first for key in listed))
