"use strict";
// Static dashboard client. API base: same origin (Caddy reverse-proxies /api/v1 to backend),
// overridable via localStorage "api_base" for local dev without the proxy.
const API_BASE = localStorage.getItem("api_base") || "";

const $ = (id) => document.getElementById(id);
let discovered = { estateId: null, houseId: null, gatewayId: null, deviceId: null };

function token() { return localStorage.getItem("access_token") || ""; }

async function api(path, options = {}) {
  const res = await fetch(`${API_BASE}${path}`, {
    ...options,
    headers: { "Content-Type": "application/json", Authorization: `Bearer ${token()}`, ...(options.headers || {}) },
  });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(body.message || `HTTP ${res.status}`);
  return body;
}

function showApp() {
  $("auth-section").hidden = true;
  $("app-section").hidden = false;
  $("conn-status").textContent = "logged in";
  loadMe();
}

async function loadMe() {
  try {
    const me = await api("/api/v1/me");
    const list = $("estates-list");
    list.innerHTML = "";
    const seen = new Set();
    for (const m of me.memberships || []) {
      if (seen.has(m.estate_id)) continue;
      seen.add(m.estate_id);
      const li = document.createElement("li");
      li.dataset.id = m.estate_id;
      li.textContent = `estate ${m.estate_id} (${m.role})`;
      li.addEventListener("click", () => selectEstate(m.estate_id));
      list.appendChild(li);
    }
  } catch (e) { setError(e); }
}

async function selectEstate(estateId) {
  discovered.estateId = estateId;
  $("selected-estate").value = estateId;
  const houses = await api(`/api/v1/estates/${estateId}/houses`);
  const list = $("houses-list");
  list.innerHTML = "";
  for (const h of houses) {
    const li = document.createElement("li");
    li.dataset.id = h.id;
    li.textContent = `house ${h.id} — ${h.label}`;
    li.addEventListener("click", () => selectHouse(h.id));
    list.appendChild(li);
  }
}

function selectHouse(houseId) {
  discovered.houseId = houseId;
  $("selected-house").value = houseId;
  refreshDevices();
}

async function refreshDevices() {
  if (!discovered.houseId) return;
  const devices = await api(`/api/v1/houses/${discovered.houseId}/devices`);
  const list = $("devices-list");
  list.innerHTML = "";
  for (const d of devices) {
    const li = document.createElement("li");
    li.dataset.id = d.id;
    const state = typeof d.state === "string" ? d.state : JSON.stringify(d.state);
    li.textContent = `${d.type} ${d.id} — ${d.name} state=${state}${d.state_assumed ? " (perkiraan)" : ""}`;
    li.addEventListener("click", () => {
      discovered.deviceId = d.id;
      discovered.gatewayId = d.gateway_id;
      $("cmd-device-id").value = d.id;
      $("selected-gateway").value = d.gateway_id;
    });
    list.appendChild(li);
  }
}

function setError(e) {
  const el = $("app-error");
  if (el) el.textContent = e.message || String(e);
}

async function login() {
  $("auth-error").textContent = "";
  try {
    const res = await fetch(`${API_BASE}/api/v1/auth/login`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ email: $("email").value, password: $("password").value }),
    });
    const body = await res.json();
    if (!res.ok) throw new Error(body.message || `HTTP ${res.status}`);
    localStorage.setItem("access_token", body.access_token);
    localStorage.setItem("refresh_token", body.refresh_token);
    showApp();
  } catch (e) { $("auth-error").textContent = e.message; }
}

async function register() {
  $("auth-error").textContent = "";
  try {
    const res = await fetch(`${API_BASE}/api/v1/auth/register`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ email: $("email").value, name: $("name").value || $("email").value, password: $("password").value }),
    });
    const body = await res.json();
    if (!res.ok) throw new Error(body.message || `HTTP ${res.status}`);
    await login();
  } catch (e) { $("auth-error").textContent = e.message; }
}

$("login-btn").addEventListener("click", login);
$("register-btn").addEventListener("click", register);
$("create-estate-btn").addEventListener("click", async () => {
  try {
    const estate = await api("/api/v1/estates", { method: "POST", body: JSON.stringify({ name: $("estate-name").value }) });
    await loadMe();
    selectEstate(estate.id);
  } catch (e) { setError(e); }
});
$("create-house-btn").addEventListener("click", async () => {
  try {
    const estateId = $("selected-estate").value || discovered.estateId;
    await api(`/api/v1/estates/${estateId}/houses`, { method: "POST", body: JSON.stringify({ label: $("house-label").value }) });
    selectEstate(estateId);
  } catch (e) { setError(e); }
});
$("create-gateway-btn").addEventListener("click", async () => {
  try {
    const houseId = $("selected-house").value || discovered.houseId;
    const gw = await api(`/api/v1/houses/${houseId}/gateways`, { method: "POST", body: JSON.stringify({ hw_id: $("gw-hw-id").value }) });
    discovered.gatewayId = gw.id;
    $("selected-gateway").value = gw.id;
    localStorage.setItem("claim_code", gw.claim_code);
    $("gateway-info").textContent = `gateway ${gw.id} mqtt_user=${gw.mqtt_username} claim_code=${gw.claim_code} (shown once)`;
  } catch (e) { setError(e); }
});
$("claim-gateway-btn").addEventListener("click", async () => {
  try {
    const code = localStorage.getItem("claim_code");
    const r = await api("/api/v1/gateways/claim", { method: "POST", body: JSON.stringify({ claim_code: code }) });
    $("gateway-info").textContent = `claimed: ${JSON.stringify(r)}`;
  } catch (e) { setError(e); }
});
$("create-device-btn").addEventListener("click", async () => {
  try {
    const gwId = $("selected-gateway").value || discovered.gatewayId;
    await api(`/api/v1/gateways/${gwId}/devices`, {
      method: "POST",
      body: JSON.stringify({ device_type: $("device-type").value, name: $("device-name").value, ble_mac: $("device-mac").value || "AA:BB:CC:DD:EE:FF" }),
    });
    refreshDevices();
  } catch (e) { setError(e); }
});
$("refresh-devices-btn").addEventListener("click", () => refreshDevices().catch(setError));
$("send-command-btn").addEventListener("click", async () => {
  try {
    const deviceId = $("cmd-device-id").value || discovered.deviceId;
    let payload = { action: $("cmd-action").value || "SET" };
    try { payload = { ...payload, ...JSON.parse($("cmd-action").value || "{}") }; } catch { /* plain action text */ }
    const cmd = await api(`/api/v1/devices/${deviceId}/commands`, { method: "POST", body: JSON.stringify({ payload, source: "web" }) });
    $("command-status").textContent = `command ${cmd.request_id} status=${cmd.status} ttl_s=${cmd.ttl_s}`;
    const poll = setInterval(async () => {
      try {
        const c = await api(`/api/v1/commands/${cmd.request_id}`);
        $("command-status").textContent = `command ${c.request_id} status=${c.status}`;
        if (c.status !== "pending") { clearInterval(poll); refreshDevices(); }
      } catch { clearInterval(poll); }
    }, 1000);
    setTimeout(() => clearInterval(poll), 30000);
  } catch (e) { setError(e); }
});
$("upload-firmware-btn").addEventListener("click", async () => {
  try {
    const file = $("fw-file").files[0];
    if (!file) throw new Error("choose a firmware file first");
    const form = new FormData();
    form.append("file", file);
    form.append("target", $("fw-target").value || "gateway");
    form.append("version", $("fw-version").value || "1.0.0");
    const res = await fetch(`${API_BASE}/api/v1/firmware`, { method: "POST", headers: { Authorization: `Bearer ${token()}` }, body: form });
    const body = await res.json();
    if (!res.ok) throw new Error(body.message || `HTTP ${res.status}`);
    localStorage.setItem("firmware_id", body.id);
    $("ota-status").textContent = `firmware ${body.id} sha256=${body.sha256}`;
  } catch (e) { setError(e); }
});
$("create-ota-job-btn").addEventListener("click", async () => {
  try {
    const job = await api("/api/v1/ota/jobs", {
      method: "POST",
      body: JSON.stringify({ firmware_id: localStorage.getItem("firmware_id"), scope: "house", house_id: $("selected-house").value || discovered.houseId }),
    });
    $("ota-status").textContent = `ota job ${job.job_id} targets=${job.targets.length}`;
  } catch (e) { setError(e); }
});

if (token()) showApp();
