#!/usr/bin/env python3
"""What an approved pairing with Easy Connect leaves on a computer (server/src/remote_access/pair_device.rs), written while
gxserver is stopped: the lab has no person to click Approve. Reads the phone's keys as JSON, answers its id and token."""
import base64, datetime, hashlib, json, os, secrets, sqlite3, sys, uuid

phone = json.load(sys.stdin)
now = datetime.datetime.now(datetime.timezone.utc)
iso = lambda time: time.strftime("%Y-%m-%dT%H:%M:%S.") + f"{time.microsecond // 1000:03d}Z"
device, token = uuid.uuid4().hex, "gxd_" + base64.urlsafe_b64encode(secrets.token_bytes(32)).decode().rstrip("=")
expires = now + datetime.timedelta(days=60)
kind, blob = phone["sshPublicKey"].split()[:2]
db = sqlite3.connect("file:" + os.path.expanduser("~/.local/state/ghostex/gxserver/state.db") + "?mode=rw", uri=True)
row = {
    "id": device, "name": "Lab phone", "platform": "android",
    "sshKeyFingerprint": "SHA256:" + base64.b64encode(hashlib.sha256(base64.b64decode(blob)).digest()).decode().rstrip("="),
    "tailcatClientKey": phone["tailcatClientKey"], "apiTokenHash": hashlib.sha256(token.encode()).hexdigest(),
    "pairedAt": iso(now), "status": "paired", "deviceKeyAlgorithm": "ecdsaP256Sha256", "deviceKeyPublic": phone["deviceKey"],
    "deviceKeyId": hashlib.sha256(base64.b64decode(phone["deviceKey"])).hexdigest()[:32], "apiTokenExpiresAt": iso(expires), "legacyKeyLineRemoved": 0,
}
db.execute(f"INSERT INTO remote_paired_devices ({','.join(row)}) VALUES ({','.join('?' * len(row))})", list(row.values()))
# A second phone: the first one's key stays.
known = db.execute("SELECT allowedClientKeysCsv FROM tailcat_state").fetchone()
keys = [key for key in (known[0].split(",") if known else []) if key] + [phone["tailcatClientKey"]]
db.execute("DELETE FROM tailcat_state")
db.execute(
    "INSERT INTO tailcat_state (stateId, enabled, portsCsv, allowedClientKeysCsv, createdAt, updatedAt, relayMode, relayCustomHost) VALUES ('global', 1, '22,58744', ?, ?, ?, 'ghostex', '')",
    (",".join(dict.fromkeys(keys)), iso(now), iso(now)),
)
db.commit()
with open(os.path.expanduser("~/.ssh/authorized_keys"), "a") as file:
    file.write(f"restrict,pty,port-forwarding {kind} {blob} ghostex-paired:{device} Lab phone\n")
print(json.dumps({"deviceId": device, "token": token, "expiresAtMs": int(expires.timestamp() * 1000)}))
