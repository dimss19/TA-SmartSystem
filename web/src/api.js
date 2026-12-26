// Thin API client. Same-origin in production (Caddy proxies /api/v1);
// Vite dev server proxies /api to 127.0.0.1:8080. Override with localStorage api_base.

const BASE = () => localStorage.getItem("api_base") || "";

export function getToken() {
  return localStorage.getItem("access_token") || "";
}

export function setTokens(access, refresh) {
  if (access) localStorage.setItem("access_token", access);
  if (refresh) localStorage.setItem("refresh_token", refresh);
}

export function clearTokens() {
  localStorage.removeItem("access_token");
  localStorage.removeItem("refresh_token");
}

async function parse(res) {
  const body = await res.json().catch(() => ({}));
  if (!res.ok) {
    const err = new Error(body.message || `HTTP ${res.status}`);
    err.status = res.status;
    throw err;
  }
  return body;
}

async function refreshOnce() {
  const refresh = localStorage.getItem("refresh_token");
  if (!refresh) return false;
  const res = await fetch(`${BASE()}/api/v1/auth/refresh`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ refresh_token: refresh }),
  }).catch(() => null);
  if (!res || !res.ok) return false;
  const body = await res.json().catch(() => ({}));
  if (!body.access_token) return false;
  setTokens(body.access_token, body.refresh_token);
  return true;
}

export async function api(path, options = {}) {
  const build = () => ({
    ...options,
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${getToken()}`,
      ...(options.headers || {}),
    },
  });
  let res = await fetch(`${BASE()}${path}`, build());
  if (res.status === 401 && (await refreshOnce())) {
    res = await fetch(`${BASE()}${path}`, build());
  }
  return parse(res);
}

export async function apiForm(path, formData) {
  let res = await fetch(`${BASE()}${path}`, {
    method: "POST",
    headers: { Authorization: `Bearer ${getToken()}` },
    body: formData,
  });
  if (res.status === 401 && (await refreshOnce())) {
    res = await fetch(`${BASE()}${path}`, {
      method: "POST",
      headers: { Authorization: `Bearer ${getToken()}` },
      body: formData,
    });
  }
  return parse(res);
}

export const auth = {
  async login(email, password) {
    const res = await fetch(`${BASE()}/api/v1/auth/login`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ email, password }),
    });
    const body = await parse(res);
    setTokens(body.access_token, body.refresh_token);
    return body;
  },
  async register(name, email, password) {
    const res = await fetch(`${BASE()}/api/v1/auth/register`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ email, name: name || email, password }),
    });
    return parse(res);
  },
  async logout() {
    const refresh = localStorage.getItem("refresh_token");
    if (refresh) {
      await api("/api/v1/auth/logout", {
        method: "POST",
        body: JSON.stringify({ refresh_token: refresh }),
      }).catch(() => {});
    }
    clearTokens();
  },
};
