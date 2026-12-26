import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AirVent, Bell, CalendarClock, Cpu, DoorOpen, LayoutDashboard, Lightbulb,
  LogOut, Plus, Power, RefreshCw, ShieldCheck, Tv, Upload, Wifi,
} from "lucide-react";
import { api, apiForm, auth, clearTokens, getToken } from "./api.js";

const DEVICE_META = {
  light: { label: "Lampu", icon: Lightbulb, accent: "bg-amber-100 text-amber-700" },
  gate: { label: "Gerbang", icon: DoorOpen, accent: "bg-rose-100 text-rose-700" },
  ac: { label: "AC", icon: AirVent, accent: "bg-sky-100 text-sky-700" },
  tv: { label: "TV", icon: Tv, accent: "bg-violet-100 text-violet-700" },
};

function statusStyle(status) {
  if (status === "ok") return "bg-emerald-100 text-emerald-700";
  if (status === "pending") return "bg-amber-100 text-amber-700";
  if (status === "timeout") return "bg-orange-100 text-orange-700";
  if (status) return "bg-red-100 text-red-700";
  return "bg-slate-100 text-slate-500";
}

function Toggle({ on, onChange }) {
  return (
    <button
      type="button"
      onClick={() => onChange(!on)}
      className={`relative h-7 w-12 rounded-full transition-colors ${on ? "bg-emerald-500" : "bg-slate-300"}`}
      aria-pressed={on}
    >
      <span className={`absolute top-0.5 h-6 w-6 rounded-full bg-white shadow transition-all ${on ? "left-[22px]" : "left-0.5"}`} />
    </button>
  );
}

function ChipRow({ options, value, onChange }) {
  return (
    <div className="flex flex-wrap gap-1.5">
      {options.map((opt) => (
        <button
          key={opt}
          type="button"
          onClick={() => onChange(opt)}
          className={`rounded-full px-3 py-1 text-xs font-semibold transition ${
            value === opt ? "bg-slate-900 text-white" : "bg-slate-100 text-slate-600 hover:bg-slate-200"
          }`}
        >
          {opt}
        </button>
      ))}
    </div>
  );
}

function Field({ label, children }) {
  return (
    <label className="block">
      <span className="mb-1 block text-xs font-semibold uppercase tracking-wide text-slate-500">{label}</span>
      {children}
    </label>
  );
}

const inputCls =
  "w-full rounded-xl border border-slate-200 bg-white px-3 py-2 text-sm outline-none transition focus:border-indigo-400 focus:ring-2 focus:ring-indigo-100";

function DeviceCard({ device, statusText, onSelect, onSend }) {
  const meta = DEVICE_META[device.type] || DEVICE_META.light;
  const Icon = meta.icon;
  const state = device.state && typeof device.state === "object" ? device.state : {};
  const [power, setPower] = useState(Boolean(state.power));
  const [temp, setTemp] = useState(Number(state.temp_c ?? 24));
  const [mode, setMode] = useState(state.mode || "COOL");
  const [fan, setFan] = useState(state.fan_speed || "AUTO");
  const [volume, setVolume] = useState(Number(state.volume ?? 10));
  const [input, setInput] = useState(state.input || "HDMI1");
  const [confirmGate, setConfirmGate] = useState(null);

  useEffect(() => { setPower(Boolean(state.power)); }, [state.power]);
  useEffect(() => { if (state.temp_c != null) setTemp(Number(state.temp_c)); }, [state.temp_c]);

  const status = statusText ? statusText.replace("status=", "") : "";

  return (
    <div
      data-testid="device-card"
      data-type={device.type}
      onClick={onSelect}
      className="cursor-pointer rounded-2xl bg-white p-4 shadow-sm ring-1 ring-slate-200/70 transition hover:shadow-md"
    >
      <div className="flex items-start justify-between gap-3">
        <div className="flex items-center gap-3">
          <span className={`flex h-10 w-10 items-center justify-center rounded-xl ${meta.accent}`}>
            <Icon size={20} />
          </span>
          <div>
            <p className="text-sm font-bold text-slate-800">{device.name || meta.label}</p>
            <p className="text-xs text-slate-400">
              {meta.label} · {String(device.id).slice(0, 8)}
              {device.state_assumed ? " · perkiraan (IR satu arah)" : ""}
            </p>
          </div>
        </div>
        <span className={`rounded-full px-2.5 py-1 text-[11px] font-bold ${statusStyle(status)}`}>
          {status || "siap"}
        </span>
      </div>

      <p className="mt-3 truncate rounded-lg bg-slate-50 px-2.5 py-1.5 font-mono text-[11px] text-slate-500">
        {JSON.stringify(state)}
      </p>

      <div className="mt-3" onClick={(e) => e.stopPropagation()}>
        {device.type === "light" && (
          <div className="flex items-center justify-between">
            <span className="text-sm font-medium text-slate-600">Daya</span>
            <div className="flex items-center gap-2">
              <Toggle on={power} onChange={setPower} />
              <button className="btn-primary" onClick={() => onSend({ action: "SET", power })}>Kirim</button>
            </div>
          </div>
        )}

        {device.type === "gate" && (
          <div className="flex gap-2">
            <button className="btn-danger flex-1" onClick={() => setConfirmGate("OPEN")}>Buka</button>
            <button className="btn-primary flex-1" onClick={() => setConfirmGate("CLOSE")}>Tutup</button>
          </div>
        )}

        {device.type === "ac" && (
          <div className="space-y-2.5">
            <div className="flex items-center justify-between">
              <span className="text-sm font-medium text-slate-600">Daya</span>
              <Toggle on={power} onChange={setPower} />
            </div>
            <div>
              <div className="mb-1 flex justify-between text-xs font-medium text-slate-500">
                <span>Suhu target</span><span>{temp}°C</span>
              </div>
              <input type="range" min="16" max="30" value={temp} onChange={(e) => setTemp(Number(e.target.value))} className="w-full accent-indigo-600" />
            </div>
            <ChipRow options={["COOL", "HEAT", "DRY", "FAN"]} value={mode} onChange={setMode} />
            <ChipRow options={["AUTO", "LOW", "MED", "HIGH"]} value={fan} onChange={setFan} />
            <button className="btn-primary w-full" onClick={() => onSend({ action: "SET", power, temp_c: Number(temp), mode, fan_speed: fan })}>Kirim ke AC</button>
          </div>
        )}

        {device.type === "tv" && (
          <div className="space-y-2.5">
            <div className="flex items-center justify-between">
              <span className="text-sm font-medium text-slate-600">Daya</span>
              <Toggle on={power} onChange={setPower} />
            </div>
            <div>
              <div className="mb-1 flex justify-between text-xs font-medium text-slate-500">
                <span>Volume</span><span>{volume}</span>
              </div>
              <input type="range" min="0" max="50" value={volume} onChange={(e) => setVolume(Number(e.target.value))} className="w-full accent-indigo-600" />
            </div>
            <ChipRow options={["HDMI1", "HDMI2", "TV"]} value={input} onChange={setInput} />
            <button className="btn-primary w-full" onClick={() => onSend({ action: "SET", power, volume: Number(volume), input })}>Kirim ke TV</button>
          </div>
        )}
      </div>

      {confirmGate && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-900/50 p-4" onClick={(e) => e.stopPropagation()}>
          <div className="w-full max-w-sm rounded-2xl bg-white p-5 shadow-xl">
            <p className="text-base font-bold text-slate-800">Konfirmasi gerbang</p>
            <p className="mt-1 text-sm text-slate-500">
              {confirmGate === "OPEN" ? "Buka gerbang rumah ini?" : "Tutup gerbang rumah ini?"}
            </p>
            <div className="mt-4 flex gap-2">
              <button className="btn-ghost flex-1" onClick={() => setConfirmGate(null)}>Batal</button>
              <button
                className="btn-primary flex-1"
                onClick={() => {
                  const a = confirmGate;
                  setConfirmGate(null);
                  onSend({ action: a });
                }}
              >
                Ya, {confirmGate === "OPEN" ? "buka" : "tutup"}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function LoginPage({ onAuthed }) {
  const [email, setEmail] = useState("");
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function run(fn) {
    setBusy(true); setError("");
    try {
      await fn();
      onAuthed();
    } catch (e) {
      setError(e.message || "Gagal");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex min-h-screen items-center justify-center bg-gradient-to-br from-slate-900 via-indigo-950 to-slate-800 p-4">
      <div className="w-full max-w-md rounded-3xl bg-white p-8 shadow-2xl">
        <div className="mb-6 flex items-center gap-3">
          <span className="flex h-11 w-11 items-center justify-center rounded-2xl bg-indigo-600 text-white">
            <Cpu size={22} />
          </span>
          <div>
            <h1 className="text-xl font-extrabold text-slate-900">TA Smart System</h1>
            <p className="text-xs text-slate-400">Dashboard smart home perumahan</p>
          </div>
        </div>
        <div className="space-y-3">
          <Field label="Email">
            <input data-testid="login-email" className={inputCls} type="email" value={email} onChange={(e) => setEmail(e.target.value)} placeholder="nama@email.id" />
          </Field>
          <Field label="Nama (untuk register)">
            <input data-testid="login-name" className={inputCls} type="text" value={name} onChange={(e) => setName(e.target.value)} placeholder="Nama panggilan" />
          </Field>
          <Field label="Password">
            <input data-testid="login-password" className={inputCls} type="password" value={password} onChange={(e) => setPassword(e.target.value)} placeholder="Minimal 8 karakter" />
          </Field>
        </div>
        {error && <p className="mt-3 rounded-xl bg-red-50 px-3 py-2 text-sm font-medium text-red-600">{error}</p>}
        <div className="mt-5 flex gap-2">
          <button
            data-testid="btn-login"
            disabled={busy}
            className="btn-primary flex-1 disabled:opacity-50"
            onClick={() => run(() => auth.login(email.trim(), password))}
          >
            Masuk
          </button>
          <button
            data-testid="btn-register"
            disabled={busy}
            className="btn-ghost flex-1 disabled:opacity-50"
            onClick={() => run(async () => { await auth.register(name.trim(), email.trim(), password); await auth.login(email.trim(), password); })}
          >
            Register
          </button>
        </div>
        <p className="mt-4 flex items-center gap-1.5 text-xs text-slate-400">
          <ShieldCheck size={14} /> Password di-hash Argon2id, akses hanya rumah Anda sendiri.
        </p>
      </div>
    </div>
  );
}

export default function App() {
  const [authed, setAuthed] = useState(Boolean(getToken()));
  const [me, setMe] = useState(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [estates, setEstates] = useState([]);
  const [estateId, setEstateId] = useState(null);
  const [estateName, setEstateName] = useState("");
  const [houses, setHouses] = useState([]);
  const [houseId, setHouseId] = useState(null);
  const [houseLabel, setHouseLabel] = useState("");
  const [devices, setDevices] = useState([]);
  const [gatewayId, setGatewayId] = useState(null);
  const [gatewayInfo, setGatewayInfo] = useState("");
  const [hwId, setHwId] = useState("");
  const [claimCode, setClaimCode] = useState("");
  const [deviceType, setDeviceType] = useState("light");
  const [deviceName, setDeviceName] = useState("");
  const [deviceMac, setDeviceMac] = useState("");
  const [selectedDeviceId, setSelectedDeviceId] = useState(null);
  const [schedules, setSchedules] = useState([]);
  const [cron, setCron] = useState("0 18 * * *");
  const [tz, setTz] = useState("Asia/Jakarta");
  const [schedPower, setSchedPower] = useState(true);
  const [firmwareId, setFirmwareId] = useState(null);
  const [otaStatus, setOtaStatus] = useState("");
  const [cmdStatus, setCmdStatus] = useState({});
  const fwFileRef = useRef(null);
  const fwTargetRef = useRef(null);
  const fwVersionRef = useRef(null);

  const fail = useCallback((e) => setError(e.message || String(e)), []);

  const loadMe = useCallback(async () => {
    const res = await api("/api/v1/me");
    setMe(res);
    const seen = new Set();
    const list = [];
    for (const m of res.memberships || []) {
      if (!seen.has(m.estate_id)) { seen.add(m.estate_id); list.push(m); }
    }
    setEstates(list);
    return res;
  }, []);

  const loadHouses = useCallback(async (eid) => {
    const res = await api(`/api/v1/estates/${eid}/houses`);
    setHouses(Array.isArray(res) ? res : []);
  }, []);

  const loadDevices = useCallback(async (hid) => {
    const res = await api(`/api/v1/houses/${hid}/devices`);
    setDevices(Array.isArray(res) ? res : []);
  }, []);

  const loadSchedules = useCallback(async (did) => {
    const res = await api(`/api/v1/devices/${did}/schedules`);
    setSchedules(Array.isArray(res) ? res : []);
  }, []);

  useEffect(() => {
    if (!authed) return;
    loadMe().catch((e) => { fail(e); if (e.status === 401) { clearTokens(); setAuthed(false); } });
  }, [authed, loadMe, fail]);

  useEffect(() => {
    if (estateId) loadHouses(estateId).catch(fail);
  }, [estateId, loadHouses, fail]);

  useEffect(() => {
    if (!houseId) return;
    loadDevices(houseId).catch(fail);
    const t = setInterval(() => loadDevices(houseId).catch(() => {}), 5000);
    return () => clearInterval(t);
  }, [houseId, loadDevices, fail]);

  useEffect(() => {
    if (selectedDeviceId) loadSchedules(selectedDeviceId).catch(fail);
  }, [selectedDeviceId, loadSchedules, fail]);

  const sendCommand = useCallback(async (device, payload) => {
    setError("");
    try {
      const cmd = await api(`/api/v1/devices/${device.id}/commands`, {
        method: "POST",
        body: JSON.stringify({ payload, source: "web" }),
      });
      setCmdStatus((s) => ({ ...s, [device.id]: `status=pending` }));
      for (let i = 0; i < 40; i++) {
        await new Promise((r) => setTimeout(r, 750));
        const cur = await api(`/api/v1/commands/${cmd.request_id}`).catch(() => null);
        if (!cur) continue;
        setCmdStatus((s) => ({ ...s, [device.id]: `status=${cur.status}` }));
        if (cur.status !== "pending") {
          if (houseId) loadDevices(houseId).catch(() => {});
          return;
        }
      }
      setCmdStatus((s) => ({ ...s, [device.id]: "status=timeout" }));
    } catch (e) {
      setCmdStatus((s) => ({ ...s, [device.id]: "status=error" }));
      fail(e);
    }
  }, [houseId, loadDevices, fail]);

  const stats = useMemo(() => ({
    houses: houses.length || estates.length,
    devices: devices.length,
    pending: Object.values(cmdStatus).filter((s) => s === "status=pending").length,
  }), [houses, estates, devices, cmdStatus]);

  if (!authed) return <LoginPage onAuthed={() => setAuthed(true)} />;

  async function logout() {
    await auth.logout();
    setAuthed(false);
  }

  return (
    <div className="flex min-h-screen">
      {/* Sidebar */}
      <aside className="nice-scroll sticky top-0 hidden h-screen w-64 shrink-0 flex-col bg-slate-900 p-5 text-slate-200 md:flex">
        <div className="flex items-center gap-3">
          <span className="flex h-10 w-10 items-center justify-center rounded-xl bg-indigo-600 text-white"><Cpu size={20} /></span>
          <div>
            <p className="font-extrabold text-white">TA Smart System</p>
            <p className="text-[11px] text-slate-400">Smart home perumahan</p>
          </div>
        </div>
        <nav className="mt-8 space-y-1 text-sm font-medium">
          {[
            ["Ringkasan", "#ringkasan", LayoutDashboard],
            ["Perangkat", "#perangkat", Lightbulb],
            ["Jadwal", "#jadwal", CalendarClock],
            ["Gateway", "#gateway", Cpu],
            ["OTA Firmware", "#ota", Upload],
          ].map(([label, href, Icon]) => (
            <a key={href} href={href} className="flex items-center gap-2.5 rounded-xl px-3 py-2 transition hover:bg-slate-800 hover:text-white">
              <Icon size={16} /> {label}
            </a>
          ))}
        </nav>
        <div className="mt-auto rounded-2xl bg-slate-800/80 p-3 text-xs leading-relaxed text-slate-300">
          <p className="flex items-center gap-1.5 font-semibold text-white"><ShieldCheck size={14} /> Akses terisolasi</p>
          <p className="mt-1">Setiap akun hanya melihat estate dan rumahnya sendiri, di API maupun MQTT.</p>
        </div>
        <button onClick={logout} className="mt-4 flex items-center gap-2 rounded-xl px-3 py-2 text-sm font-medium text-slate-300 transition hover:bg-slate-800 hover:text-white">
          <LogOut size={16} /> Keluar
        </button>
      </aside>

      {/* Main */}
      <main className="min-w-0 flex-1 p-4 sm:p-6">
        <header className="mb-5 flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-2xl font-extrabold text-slate-900">Dashboard</h1>
            <p className="text-sm text-slate-500">
              {me?.user?.email ? `Masuk sebagai ${me.user.email}` : "Memuat profil..."}
            </p>
          </div>
          <div className="flex items-center gap-2">
            <button
              className="btn-ghost flex items-center gap-1.5"
              onClick={() => { loadMe().catch(fail); if (houseId) loadDevices(houseId).catch(fail); }}
            >
              <RefreshCw size={15} /> Segarkan
            </button>
            <button className="btn-ghost flex items-center gap-1.5 md:hidden" onClick={logout}>
              <LogOut size={15} /> Keluar
            </button>
          </div>
        </header>

        {error && <p className="mb-4 rounded-xl bg-red-50 px-4 py-3 text-sm font-medium text-red-600">{error}</p>}
        {notice && <p className="mb-4 rounded-xl bg-emerald-50 px-4 py-3 text-sm font-medium text-emerald-700">{notice}</p>}

        <section id="ringkasan" className="mb-6 grid grid-cols-3 gap-3">
          {[
            [stats.houses, "Rumah terlihat"],
            [stats.devices, "Device di rumah terpilih"],
            [stats.pending, "Perintah menunggu ack"],
          ].map(([v, l]) => (
            <div key={l} className="rounded-2xl bg-white p-4 shadow-sm ring-1 ring-slate-200/70">
              <p className="text-2xl font-extrabold text-slate-900">{v}</p>
              <p className="text-xs font-medium text-slate-400">{l}</p>
            </div>
          ))}
        </section>

        {/* Estate + House */}
        <section className="mb-6 grid gap-4 lg:grid-cols-2">
          <div className="card">
            <h2 className="card-title">Perumahan (estate)</h2>
            <div className="mt-3 flex gap-2">
              <input data-testid="estate-name" className={inputCls} value={estateName} onChange={(e) => setEstateName(e.target.value)} placeholder="Nama perumahan" />
              <button
                data-testid="btn-create-estate"
                className="btn-primary shrink-0"
                onClick={async () => {
                  try {
                    const est = await api("/api/v1/estates", { method: "POST", body: JSON.stringify({ name: estateName }) });
                    await loadMe();
                    setEstateId(est.id);
                    setNotice("Estate dibuat");
                  } catch (e) { fail(e); }
                }}
              >
                <Plus size={15} /> Buat
              </button>
            </div>
            <ul className="mt-3 space-y-1.5">
              {estates.map((e) => (
                <li key={e.estate_id}>
                  <button
                    onClick={() => { setEstateId(e.estate_id); setHouseId(null); }}
                    className={`w-full rounded-xl px-3 py-2 text-left text-sm font-medium transition ${
                      estateId === e.estate_id ? "bg-indigo-600 text-white" : "bg-slate-50 text-slate-700 hover:bg-slate-100"
                    }`}
                  >
                    Estate {e.estate_id} <span className="opacity-60">· {e.role}</span>
                  </button>
                </li>
              ))}
              {estates.length === 0 && <li className="text-sm text-slate-400">Belum ada estate. Buat estate pertama Anda.</li>}
            </ul>
          </div>

          <div className="card">
            <h2 className="card-title">Rumah (house)</h2>
            <div className="mt-3 flex gap-2">
              <input data-testid="house-label" className={inputCls} value={houseLabel} onChange={(e) => setHouseLabel(e.target.value)} placeholder="Label rumah, mis. A1" disabled={!estateId} />
              <button
                data-testid="btn-create-house"
                className="btn-primary shrink-0 disabled:opacity-50"
                disabled={!estateId}
                onClick={async () => {
                  try {
                    await api(`/api/v1/estates/${estateId}/houses`, { method: "POST", body: JSON.stringify({ label: houseLabel }) });
                    await loadHouses(estateId);
                    setNotice("Rumah dibuat. Klik rumah untuk membuka perangkatnya.");
                  } catch (e) { fail(e); }
                }}
              >
                <Plus size={15} /> Buat
              </button>
            </div>
            <ul className="mt-3 space-y-1.5">
              {houses.map((h) => (
                <li key={h.id}>
                  <button
                    onClick={() => setHouseId(h.id)}
                    className={`w-full rounded-xl px-3 py-2 text-left text-sm font-medium transition ${
                      houseId === h.id ? "bg-indigo-600 text-white" : "bg-slate-50 text-slate-700 hover:bg-slate-100"
                    }`}
                  >
                    {h.label} <span className="opacity-60">· {h.id}</span>
                  </button>
                </li>
              ))}
              {estateId && houses.length === 0 && <li className="text-sm text-slate-400">Belum ada rumah di estate ini.</li>}
              {!estateId && <li className="text-sm text-slate-400">Pilih estate dulu.</li>}
            </ul>
          </div>
        </section>

        {houseId && (
          <>
            {/* Gateway */}
            <section id="gateway" className="card mb-6">
              <h2 className="card-title flex items-center gap-2"><Cpu size={18} /> Gateway perumahan</h2>
              <div className="mt-3 grid gap-3 sm:grid-cols-2">
                <Field label="Hardware ID gateway">
                  <input data-testid="hw-id" className={inputCls} value={hwId} onChange={(e) => setHwId(e.target.value)} placeholder="HW-001" />
                </Field>
                <div className="flex items-end gap-2">
                  <button
                    data-testid="btn-create-gateway"
                    className="btn-primary"
                    onClick={async () => {
                      try {
                        const gw = await api(`/api/v1/houses/${houseId}/gateways`, { method: "POST", body: JSON.stringify({ hw_id: hwId }) });
                        setGatewayId(gw.id);
                        setClaimCode(gw.claim_code || "");
                        setGatewayInfo(`Gateway ${gw.id} · MQTT user ${gw.mqtt_username} · claim code ${gw.claim_code} (sekali tampil)`);
                        setNotice("Gateway dibuat. Selesaikan claim dari app Android/master gardu di lokasi.");
                      } catch (e) { fail(e); }
                    }}
                  >
                    Buat gateway
                  </button>
                </div>
                <Field label="Claim code (sekali pakai)">
                  <input data-testid="claim-code" className={inputCls} value={claimCode} onChange={(e) => setClaimCode(e.target.value)} />
                </Field>
                <div className="flex items-end">
                  <button
                    data-testid="btn-claim-gateway"
                    className="btn-ghost"
                    onClick={async () => {
                      try {
                        await api("/api/v1/gateways/claim", { method: "POST", body: JSON.stringify({ claim_code: claimCode }) });
                        setNotice("Gateway berhasil di-claim ke rumah ini");
                      } catch (e) { fail(e); }
                    }}
                  >
                    Claim gateway
                  </button>
                </div>
              </div>
              {gatewayInfo && <p className="mt-3 rounded-xl bg-indigo-50 px-3 py-2 font-mono text-xs text-indigo-700">{gatewayInfo}</p>}
              <p className="mt-2 flex items-start gap-1.5 text-xs text-slate-400">
                <Wifi size={14} className="mt-0.5 shrink-0" />
                Provisioning Wi-Fi gateway dilakukan lewat BLE dari app Android (layar Provisioning), lalu gateway reboot dan tersambung broker MQTT TLS.
              </p>
            </section>

            {/* Devices */}
            <section id="perangkat" className="card mb-6">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h2 className="card-title">Perangkat rumah</h2>
                <button data-testid="btn-refresh-devices" className="btn-ghost flex items-center gap-1.5" onClick={() => loadDevices(houseId).catch(fail)}>
                  <RefreshCw size={14} /> Segarkan
                </button>
              </div>
              <div className="mt-3 grid gap-3 sm:grid-cols-[140px_1fr_1fr_auto]">
                <select data-testid="device-type" className={inputCls} value={deviceType} onChange={(e) => setDeviceType(e.target.value)}>
                  <option value="light">Lampu</option>
                  <option value="gate">Gerbang</option>
                  <option value="ac">AC</option>
                  <option value="tv">TV</option>
                </select>
                <input data-testid="device-name" className={inputCls} value={deviceName} onChange={(e) => setDeviceName(e.target.value)} placeholder="Nama device" />
                <input data-testid="device-mac" className={inputCls} value={deviceMac} onChange={(e) => setDeviceMac(e.target.value)} placeholder="BLE MAC, mis. AA:BB:..." />
                <button
                  data-testid="btn-create-device"
                  className="btn-primary"
                  onClick={async () => {
                    try {
                      if (!gatewayId) { setError("Buat gateway dulu untuk mendapatkan gateway_id"); return; }
                      await api(`/api/v1/gateways/${gatewayId}/devices`, {
                        method: "POST",
                        body: JSON.stringify({
                          device_type: deviceType,
                          name: deviceName || deviceType,
                          ble_mac: deviceMac || "AA:BB:CC:DD:EE:FF",
                        }),
                      });
                      await loadDevices(houseId);
                      setNotice("Device ditambahkan (maks. 8 node per gateway)");
                    } catch (e) { fail(e); }
                  }}
                >
                  Tambah device
                </button>
              </div>

              <div className="mt-5 grid gap-4 md:grid-cols-2 xl:grid-cols-3">
                {devices.map((d) => (
                  <DeviceCard
                    key={d.id}
                    device={d}
                    statusText={cmdStatus[d.id] || ""}
                    onSelect={() => setSelectedDeviceId(d.id)}
                    onSend={(payload) => sendCommand(d, payload)}
                  />
                ))}
                {devices.length === 0 && (
                  <p className="text-sm text-slate-400 md:col-span-2 xl:col-span-3">
                    Belum ada device. Buat gateway lalu tambah device; pairing BLE node dilakukan gateway saat perangkat dinyalakan.
                  </p>
                )}
              </div>
            </section>

            {/* Schedules */}
            <section id="jadwal" className="card mb-6">
              <h2 className="card-title flex items-center gap-2"><CalendarClock size={18} /> Jadwal perangkat</h2>
              <p className="mt-1 text-xs text-slate-400">
                Jadwal disimpan di gateway dan tetap jalan saat internet mati. Device terpilih: {selectedDeviceId ? selectedDeviceId.slice(0, 8) : "(klik kartu device)"}
              </p>
              <div className="mt-3 grid gap-3 sm:grid-cols-[1fr_180px_auto_auto] sm:items-end">
                <Field label="Cron (5 field)">
                  <input className={inputCls} value={cron} onChange={(e) => setCron(e.target.value)} />
                </Field>
                <Field label="Timezone">
                  <input className={inputCls} value={tz} onChange={(e) => setTz(e.target.value)} />
                </Field>
                <div className="flex items-center gap-2 pb-2">
                  <span className="text-sm text-slate-600">Nyalakan</span>
                  <Toggle on={schedPower} onChange={setSchedPower} />
                </div>
                <button
                  className="btn-primary disabled:opacity-50"
                  disabled={!selectedDeviceId}
                  onClick={async () => {
                    try {
                      await api(`/api/v1/devices/${selectedDeviceId}/schedules`, {
                        method: "POST",
                        body: JSON.stringify({ cron: cron.trim(), timezone: tz.trim(), action: { action: "SET", power: schedPower } }),
                      });
                      await loadSchedules(selectedDeviceId);
                      setNotice("Jadwal dibuat dan disinkronkan ke gateway");
                    } catch (e) { fail(e); }
                  }}
                >
                  Buat jadwal
                </button>
              </div>
              <ul className="mt-3 space-y-1.5">
                {schedules.map((s) => (
                  <li key={s.id} className="flex items-center justify-between rounded-xl bg-slate-50 px-3 py-2 text-sm text-slate-700">
                    <span className="font-mono text-xs">cron {s.cron} · {s.timezone}</span>
                    <span className={`rounded-full px-2 py-0.5 text-[11px] font-bold ${s.enabled ? "bg-emerald-100 text-emerald-700" : "bg-slate-200 text-slate-500"}`}>
                      {s.enabled ? "aktif" : "nonaktif"}
                    </span>
                  </li>
                ))}
                {schedules.length === 0 && <li className="text-sm text-slate-400">Belum ada jadwal untuk device ini.</li>}
              </ul>
            </section>

            {/* OTA */}
            <section id="ota" className="card mb-6">
              <h2 className="card-title flex items-center gap-2"><Upload size={18} /> OTA firmware</h2>
              <p className="mt-1 flex items-start gap-1.5 text-xs text-slate-400">
                <Bell size={14} className="mt-0.5 shrink-0" />
                Server menghitung SHA-256 saat upload. Gateway memverifikasi hash sebelum flash dan rollback otomatis bila gagal boot.
              </p>
              <div className="mt-3 grid gap-3 sm:grid-cols-[1fr_160px_160px_auto]">
                <input ref={fwFileRef} data-testid="fw-file" type="file" className={inputCls} />
                <input ref={fwTargetRef} className={inputCls} placeholder="target: gateway" defaultValue="gateway" />
                <input ref={fwVersionRef} className={inputCls} placeholder="versi: 1.0.0" defaultValue="1.0.0" />
                <button
                  className="btn-primary flex items-center gap-1.5"
                  onClick={async () => {
                    try {
                      const file = fwFileRef.current?.files?.[0];
                      if (!file) { setError("Pilih file firmware (.bin) dulu"); return; }
                      const form = new FormData();
                      form.append("file", file);
                      form.append("target", fwTargetRef.current?.value || "gateway");
                      form.append("version", fwVersionRef.current?.value || "1.0.0");
                      const fw = await apiForm("/api/v1/firmware", form);
                      setFirmwareId(fw.id);
                      setOtaStatus(`Firmware ${fw.id} · SHA-256 ${fw.sha256?.slice(0, 16)}...`);
                    } catch (e) { fail(e); }
                  }}
                >
                  <Upload size={15} /> Upload
                </button>
              </div>
              <div className="mt-3 flex flex-wrap items-center gap-2">
                <button
                  className="btn-ghost disabled:opacity-50"
                  disabled={!firmwareId}
                  onClick={async () => {
                    try {
                      const job = await api("/api/v1/ota/jobs", {
                        method: "POST",
                        body: JSON.stringify({ firmware_id: firmwareId, scope: "house", house_id: houseId }),
                      });
                      setOtaStatus(`OTA job ${job.job_id} · target gateway: ${job.targets?.length ?? 0}`);
                    } catch (e) { fail(e); }
                  }}
                >
                  Jalankan OTA untuk rumah ini
                </button>
                {otaStatus && <span className="rounded-full bg-indigo-50 px-3 py-1 font-mono text-xs text-indigo-700">{otaStatus}</span>}
              </div>
              <p className="mt-3 flex items-center gap-1.5 text-xs text-slate-400">
                <Power size={13} /> Penangguhan langganan tidak pernah mematikan kontrol lokal/fisik gerbang.
              </p>
            </section>
          </>
        )}
      </main>

    </div>
  );
}
