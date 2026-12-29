#!/usr/bin/env python3
"""TA evaluation §9.1 (simulated): RTT tombol -> ack, 30 sampel light on/off via API+simulator.
Requires compose stack + simulator --serve (run-fullstack.ps1 pattern). Prints stats.
Exit 0 if median RTT < 500 ms (PRD §7) and all acks ok.
"""
import json
import os
import statistics
import subprocess
import sys
import time
import urllib.request
import urllib.error

API = os.environ.get("API_BASE", "http://127.0.0.1:8080/api/v1")
ESTATE = "11111111-1111-1111-1111-111111111111"
HOUSE = "22222222-2222-2222-2222-222222222222"
LIGHT = "44444444-4444-4444-4444-444444444444"
SAMPLES = int(os.environ.get("LATENCY_SAMPLES", "30"))


def call(method, path, body=None, token=None):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(API + path, data=data, method=method)
    req.add_header("Content-Type", "application/json")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:
            return resp.status, json.loads(resp.read().decode() or "{}")
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read().decode() or "{}")


def main():
    suffix = str(int(time.time()))
    email = f"latency-{suffix}@example.test"
    call("POST", "/auth/register", {"email": email, "name": "LAT", "password": "password123"})
    _, login = call("POST", "/auth/login", {"email": email, "password": "password123"})
    token = login.get("access_token", "")
    container = os.environ.get("DB_CONTAINER", "")
    if container and token:
        sql = (
            "INSERT INTO memberships(user_id, estate_id, house_id, role) "
            f"SELECT id, '{ESTATE}', '{HOUSE}', 'homeowner' FROM users WHERE email='{email}' "
            "ON CONFLICT DO NOTHING;"
        )
        subprocess.run(["docker", "exec", container, "psql", "-U", "smart", "-d", "smart_home", "-c", sql],
                       capture_output=True, text=True)
    if not token:
        print("FAIL login")
        return 1

    rtts = []
    failures = 0
    for i in range(SAMPLES):
        power = i % 2 == 0
        t0 = time.time()
        status, cmd = call("POST", f"/devices/{LIGHT}/commands",
                           {"payload": {"action": "SET", "power": power}, "source": "app"}, token=token)
        if status != 202 or not cmd.get("request_id"):
            failures += 1
            continue
        deadline = time.time() + 15
        ok = False
        while time.time() < deadline:
            _, cur = call("GET", f"/commands/{cmd['request_id']}", token=token)
            if cur.get("status") == "ok":
                rtts.append((time.time() - t0) * 1000)
                ok = True
                break
            if cur.get("status") not in (None, "pending"):
                break
            time.sleep(0.05)
        if not ok:
            failures += 1
    if not rtts:
        print(f"FAIL no successful acks (failures={failures})")
        return 1
    med = statistics.median(rtts)
    print(f"samples={len(rtts)} failures={failures} median_ms={med:.1f} min_ms={min(rtts):.1f} max_ms={max(rtts):.1f}")
    ok = failures == 0 and med < 500
    print("PASS latency median < 500ms" if ok else "FAIL latency budget")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
