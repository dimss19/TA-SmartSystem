#!/usr/bin/env python3
"""IoT gateway/node simulator for TA Smart System (Python, paho-mqtt).

Mirrors the firmware contract from PRD §4:
- subscribes to {base}/{type}/{dev}/cmd and {base}/gateway/{gw}/ota
- enforces ttl_s expiry (expired gate commands are never executed)
- gate ignores pulses while moving (ack error)
- publishes retained state + ack per command, LWT online/offline on gateway status

Modes:
  python simulator.py            # acceptance scenarios, exit code = pass/fail
  python simulator.py --serve    # stay connected as a virtual gateway+nodes
  python simulator.py --load 50  # N clients publishing telemetry (TA evaluation)

Env: MQTT_HOST (127.0.0.1), MQTT_PORT (8883), MQTT_USE_TLS (1), MQTT_CA (path),
     SIM_USER/SIM_PASS (gw-sim-1/sim1pass), ESTATE_ID/HOUSE_ID/GW_ID overrides.
Fixed seed UUIDs match infra/mosquitto/acl.
"""
import argparse
import json
import os
import sys
import threading
import time

import paho.mqtt.client as mqtt

ESTATE_ID = os.environ.get("ESTATE_ID", "11111111-1111-1111-1111-111111111111")
HOUSE_ID = os.environ.get("HOUSE_ID", "22222222-2222-2222-2222-222222222222")
GW_ID = os.environ.get("GW_ID", "33333333-3333-3333-3333-333333333333")
OTHER_HOUSE_ID = "99999999-9999-9999-9999-999999999999"

DEVICES = [
    {"id": "44444444-4444-4444-4444-444444444444", "type": "light", "name": "Lampu Ruang"},
    {"id": "55555555-5555-5555-5555-555555555555", "type": "gate", "name": "Gerbang"},
    {"id": "66666666-6666-6666-6666-666666666666", "type": "ac", "name": "AC"},
    {"id": "77777777-7777-7777-7777-777777777777", "type": "tv", "name": "TV"},
]
BASE = f"estate/{ESTATE_ID}/house/{HOUSE_ID}"


def make_client(client_id, user, password, will_topic=None):
    c = mqtt.Client(
        client_id=client_id, protocol=mqtt.MQTTv311,
        callback_api_version=mqtt.CallbackAPIVersion.VERSION2,
    )
    if os.environ.get("MQTT_USE_TLS", "1") == "1":
        ca = os.environ.get("MQTT_CA", "")
        if ca:
            c.tls_set(ca_certs=ca)
        else:
            c.tls_set()
            c.tls_insecure_set(True)
    if user:
        c.username_pw_set(user, password)
    if will_topic:
        c.will_set(will_topic, payload="offline", qos=1, retain=True)
    host = os.environ.get("MQTT_HOST", "127.0.0.1")
    port = int(os.environ.get("MQTT_PORT", "8883"))
    c.connect(host, port, keepalive=30)
    c.loop_start()
    return c


class VirtualGateway:
    """Simulates gateway + its nodes with PRD safety rules."""

    def __init__(self, user, password):
        self.state = {d["id"]: {"power": False} for d in DEVICES}
        for d in DEVICES:
            if d["type"] == "ac":
                self.state[d["id"]] = {"power": False, "temp_c": 24, "mode": "COOL", "fan_speed": "AUTO"}
            if d["type"] == "tv":
                self.state[d["id"]] = {"power": False, "volume": 10, "input": "HDMI1"}
            if d["type"] == "gate":
                self.state[d["id"]] = {"position": "closed", "moving": False}
        self.gate_busy_until = 0.0
        self.seen_requests = set()
        self.acks = {}  # request_id -> ack payload
        self.lock = threading.Lock()
        self.client = make_client(
            f"sim-gw-{GW_ID[:8]}", user, password,
            will_topic=f"{BASE}/gateway/{GW_ID}/status",
        )
        self.client.on_message = self._on_message
        self.client.subscribe(f"{BASE}/+/+/cmd", qos=1)
        self.client.subscribe(f"{BASE}/gateway/{GW_ID}/ota", qos=1)
        # announce retained states + online
        for d in DEVICES:
            self._publish_state(d)
        self.client.publish(f"{BASE}/gateway/{GW_ID}/status", "online", qos=1, retain=True)

    def _publish_state(self, dev):
        self.client.publish(
            f"{BASE}/{dev['type']}/{dev['id']}/state",
            json.dumps(self.state[dev["id"]]), qos=1, retain=True,
        )

    def _ack(self, dev, request_id, result, reason=None):
        payload = {"request_id": request_id, "result": result}
        if reason:
            payload["reason"] = reason
        self.client.publish(f"{BASE}/{dev['type']}/{dev['id']}/ack", json.dumps(payload), qos=1)
        with self.lock:
            self.acks[request_id] = payload

    def _on_message(self, _client, _userdata, msg):
        try:
            data = json.loads(msg.payload.decode())
        except Exception:
            return
        parts = msg.topic.split("/")
        if msg.topic.endswith("/ota") and "gateway" in parts:
            self._handle_ota(data)
            return
        # {base}/{type}/{dev}/cmd
        dev_id = parts[-2]
        dev = next((d for d in DEVICES if d["id"] == dev_id), None)
        if dev is None:
            return
        req = data.get("request_id", "")
        # dedupe by request_id
        with self.lock:
            if req in self.seen_requests:
                return
            self.seen_requests.add(req)
        # ttl expiry: never execute expired commands (gate especially)
        ts = data.get("timestamp", 0)
        ttl = data.get("ttl_s", 30)
        if ts and (time.time() - ts) > ttl:
            self._ack(dev, req, "expired", "ttl exceeded")
            return
        if dev["type"] == "gate":
            if time.time() < self.gate_busy_until or self.state[dev["id"]].get("moving"):
                self._ack(dev, req, "error", "gate moving; pulse ignored")
                return
            action = data.get("action", "")
            if action == "OPEN":
                self.state[dev["id"]] = {"position": "open", "moving": True}
                self.gate_busy_until = time.time() + 3
                self._publish_state(dev)
                self._ack(dev, req, "ok")
                threading.Timer(3, self._gate_finish, args=(dev, "open")).start()
                return
            if action == "CLOSE":
                self.state[dev["id"]] = {"position": "closed", "moving": True}
                self.gate_busy_until = time.time() + 3
                self._publish_state(dev)
                self._ack(dev, req, "ok")
                threading.Timer(3, self._gate_finish, args=(dev, "closed")).start()
                return
            self._ack(dev, req, "error", f"unknown gate action {action}")
            return
        # generic devices (ac/tv/light): apply SET payload
        st = dict(self.state[dev["id"]])
        for k, v in data.items():
            if k not in ("request_id", "issued_by", "timestamp", "ttl_s", "action"):
                st[k] = v
        self.state[dev["id"]] = st
        self._publish_state(dev)
        self._ack(dev, req, "ok")

    def _gate_finish(self, dev, position):
        self.state[dev["id"]] = {"position": position, "moving": False}
        self._publish_state(dev)

    def _handle_ota(self, data):
        # Real signature/partition logic lives in firmware; sim reports progress.
        for status in ("downloading", "success"):
            self.client.publish(
                f"{BASE}/gateway/{GW_ID}/ota",
                json.dumps({"status": status, "version": data.get("version")}), qos=1,
            )
            time.sleep(0.2)

    def wait_ack(self, request_id, timeout=10):
        deadline = time.time() + timeout
        while time.time() < deadline:
            with self.lock:
                if request_id in self.acks:
                    return self.acks[request_id]
            time.sleep(0.1)
        return None

    def stop(self):
        self.client.publish(f"{BASE}/gateway/{GW_ID}/status", "offline", qos=1, retain=True)
        self.client.disconnect()
        self.client.loop_stop()


def send_cmd(client, dev, payload, request_id, ttl_s=30, timestamp=None):
    msg = dict(payload)
    msg.update({
        "request_id": request_id,
        "issued_by": "simulator",
        "timestamp": int(timestamp if timestamp is not None else time.time()),
        "ttl_s": ttl_s,
    })
    topic = f"{BASE}/{dev['type']}/{dev['id']}/cmd"
    client.publish(topic, json.dumps(msg), qos=1, retain=False)
    return request_id


FAILURES = []


def check(name, ok, detail=""):
    print(f"{'PASS' if ok else 'FAIL'}  {name} {detail}")
    if not ok:
        FAILURES.append(name)


def run_scenarios():
    sim_user = os.environ.get("SIM_USER", "gw-sim-1")
    sim_pass = os.environ.get("SIM_PASS", "sim1pass")
    gw = VirtualGateway(sim_user, sim_pass)
    light = next(d for d in DEVICES if d["type"] == "light")
    gate = next(d for d in DEVICES if d["type"] == "gate")
    try:
        # 1. normal command -> ack ok + state applied
        req = send_cmd(gw.client, light, {"action": "SET", "power": True}, "sim-req-1")
        ack = gw.wait_ack(req)
        check("normal light cmd ack ok", bool(ack) and ack["result"] == "ok", str(ack))
        check("light state applied", gw.state[light["id"]].get("power") is True)

        # 2. expired gate command -> ack expired, never executed
        before = gw.state[gate["id"]]["position"]
        req = send_cmd(gw.client, gate, {"action": "OPEN"}, "sim-req-expired", ttl_s=5,
                       timestamp=time.time() - 60)
        ack = gw.wait_ack(req)
        check("expired gate cmd ack expired", bool(ack) and ack["result"] == "expired", str(ack))
        check("expired gate cmd not executed", gw.state[gate["id"]]["position"] == before)

        # 3. gate busy pulse ignored
        req1 = send_cmd(gw.client, gate, {"action": "OPEN"}, "sim-req-gate-1", ttl_s=5)
        ack1 = gw.wait_ack(req1)
        req2 = send_cmd(gw.client, gate, {"action": "CLOSE"}, "sim-req-gate-2", ttl_s=5)
        ack2 = gw.wait_ack(req2)
        check("gate open ack ok", bool(ack1) and ack1["result"] == "ok", str(ack1))
        check("pulse while moving ignored", bool(ack2) and ack2["result"] == "error", str(ack2))
        time.sleep(3.5)
        check("gate finished open", gw.state[gate["id"]]["position"] == "open")

        # 4. cross-tenant ACL: gw-sim-2 must not publish into house 1 topics
        other = make_client("sim-gw-other", os.environ.get("SIM2_USER", "gw-sim-2"),
                            os.environ.get("SIM2_PASS", "sim2pass"))
        time.sleep(0.5)
        info = other.publish(f"{BASE}/light/{light['id']}/cmd", json.dumps({"request_id": "sim-req-cross"}), qos=1)
        try:
            info.wait_for_publish(timeout=5)
        except Exception:
            pass
        time.sleep(2)
        connected = other.is_connected()
        with gw.lock:
            cross_ack = "sim-req-cross" in gw.acks
        check("cross-house publish produces no execution",
              not cross_ack, f"cross_ack={cross_ack}")
        # Mosquitto grants the SUBACK but enforces read ACL at delivery time:
        # gw-sim-2 subscribes to house 1 state, house 1 publishes a marker,
        # and the marker must never be delivered to gw-sim-2.
        leaked = []

        def on_other_message(client, userdata, msg):
            leaked.append(msg.payload.decode(errors="replace"))

        other.on_message = on_other_message
        other.subscribe(f"{BASE}/light/{light['id']}/state", qos=1)
        time.sleep(1.5)
        gw.client.publish(f"{BASE}/light/{light['id']}/state",
                          json.dumps({"power": True, "marker": "SIM2-MUST-NOT-SEE"}), qos=1)
        time.sleep(2.5)
        check("cross-house state delivery filtered by ACL",
              not any("SIM2-MUST-NOT-SEE" in p for p in leaked),
              f"leaked={leaked}")
        try:
            other.disconnect()
            other.loop_stop()
        except Exception:
            pass
    finally:
        gw.stop()
    print(f"scenarios done, failures={len(FAILURES)}")
    return 1 if FAILURES else 0


def run_load(n):
    user = os.environ.get("SIM_USER", "gw-sim-1")
    password = os.environ.get("SIM_PASS", "sim1pass")
    clients = []
    start = time.time()
    for i in range(n):
        c = make_client(f"sim-load-{i}", user, password)
        c.publish(f"{BASE}/gateway/{GW_ID}/status", "online", qos=1, retain=True)
        clients.append(c)
    elapsed = time.time() - start
    print(f"load: connected {n} clients in {elapsed:.2f}s")
    for c in clients:
        c.disconnect()
        c.loop_stop()
    return 0


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--serve", action="store_true", help="stay connected as virtual gateway")
    ap.add_argument("--load", type=int, default=0, help="connect N load clients")
    args = ap.parse_args()
    if args.load:
        sys.exit(run_load(args.load))
    if args.serve:
        gw = VirtualGateway(os.environ.get("SIM_USER", "gw-sim-1"), os.environ.get("SIM_PASS", "sim1pass"))
        print("virtual gateway serving; Ctrl+C to stop")
        try:
            while True:
                time.sleep(1)
        except KeyboardInterrupt:
            gw.stop()
        sys.exit(0)
    sys.exit(run_scenarios())
