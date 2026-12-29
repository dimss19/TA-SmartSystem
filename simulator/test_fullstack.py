#!/usr/bin/env python3
"""Full-stack test: web API -> backend -> Mosquitto -> python simulator -> ack -> DB.

Requires: compose stack up (db, mosquitto, backend), seed.sql applied,
simulator.py --serve running, DB_CONTAINER env (docker exec target for psql grant).
Exit code 0 only if every check passes.
"""
import json
import os
import subprocess
import sys
import time
import urllib.request

API = os.environ.get("API_BASE", "http://127.0.0.1:8080/api/v1")
ESTATE = "11111111-1111-1111-1111-111111111111"
HOUSE = "22222222-2222-2222-2222-222222222222"
LIGHT = "44444444-4444-4444-4444-444444444444"
GATE = "55555555-5555-5555-5555-555555555555"
FAILURES = []


def call(method, path, body=None, token=None):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(API + path, data=data, method=method)
    req.add_header("Content-Type", "application/json")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            return resp.status, json.loads(resp.read().decode() or "{}")
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read().decode() or "{}")


def check(name, ok, detail=""):
    print(f"{'PASS' if ok else 'FAIL'}  {name} {detail}")
    if not ok:
        FAILURES.append(name)


def poll_command(token, request_id, timeout=20):
    deadline = time.time() + timeout
    last = {}
    while time.time() < deadline:
        _, last = call("GET", f"/commands/{request_id}", token=token)
        if last.get("status") not in (None, "pending"):
            return last
        time.sleep(0.5)
    return last


def main():
    suffix = str(int(time.time()))
    email = f"fullstack-{suffix}@example.test"
    status, _ = call("POST", "/auth/register", {"email": email, "name": "FS", "password": "password123"})
    check("register user", status == 201, f"status={status}")
    _, login = call("POST", "/auth/login", {"email": email, "password": "password123"})
    token = login.get("access_token", "")
    check("login user", bool(token))

    container = os.environ.get("DB_CONTAINER", "")
    if container:
        sql = (
            "INSERT INTO memberships(user_id, estate_id, house_id, role) "
            f"SELECT id, '{ESTATE}', '{HOUSE}', 'homeowner' FROM users WHERE email='{email}' "
            f"ON CONFLICT DO NOTHING;"
        )
        r = subprocess.run(["docker", "exec", container, "psql", "-U", "smart", "-d", "smart_home", "-c", sql],
                           capture_output=True, text=True)
        check("grant seeded-house membership in DB", r.returncode == 0, r.stderr.strip()[:200])
    else:
        check("DB_CONTAINER set (membership grant)", False, "env missing")

    _, devices = call("GET", f"/houses/{HOUSE}/devices", token=token)
    check("seeded devices visible to member", isinstance(devices, list) and len(devices) == 4,
          f"count={len(devices) if isinstance(devices, list) else devices}")

    status, cmd = call("POST", f"/devices/{LIGHT}/commands",
                       {"payload": {"action": "SET", "power": True}, "source": "app"}, token=token)
    check("create light command accepted", status == 202 and cmd.get("status") == "pending", str(cmd)[:200])
    if cmd.get("request_id"):
        final = poll_command(token, cmd["request_id"])
        check("light command acked ok via simulator", final.get("status") == "ok", str(final)[:200])
    else:
        check("light command acked ok via simulator", False, "no request_id")

    _, devices = call("GET", f"/houses/{HOUSE}/devices", token=token)
    light = next((d for d in devices if d["id"] == LIGHT), {}) if isinstance(devices, list) else {}
    state = light.get("state")
    if isinstance(state, str):
        try:
            state = json.loads(state)
        except Exception:
            state = {}
    check("device state updated from simulator retained state", (state or {}).get("power") is True, str(state))

    status, cmd = call("POST", f"/devices/{GATE}/commands",
                       {"payload": {"action": "OPEN"}, "source": "app"}, token=token)
    if cmd.get("request_id"):
        final = poll_command(token, cmd["request_id"])
        check("gate OPEN acked ok via simulator", final.get("status") == "ok", str(final)[:200])
        check("gate ttl is 5s", cmd.get("ttl_s") == 5, str(cmd.get("ttl_s")))
    else:
        check("gate OPEN acked ok via simulator", False, str(cmd)[:200])

    print(f"fullstack done, failures={len(FAILURES)}")
    return 1 if FAILURES else 0


if __name__ == "__main__":
    sys.exit(main())
