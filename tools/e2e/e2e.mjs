import { chromium } from "playwright";

const BASE = process.env.WEB_BASE || "http://127.0.0.1:4173";
const suffix = Math.random().toString(36).slice(2, 8);
const email = `e2e-${suffix}@example.test`;

const browser = await chromium.launch();
const page = await browser.newPage();
const fails = [];
const check = (name, ok) => { console.log(`${ok ? "PASS" : "FAIL"}  ${name}`); if (!ok) fails.push(name); };

try {
  await page.goto(BASE);
  await page.fill("#email", email);
  await page.fill("#name", "E2E User");
  await page.fill("#password", "password123");
  await page.click("#register-btn");
  await page.waitForSelector("#app-section:not([hidden])", { timeout: 10000 });
  check("register + auto login shows dashboard", true);

  await page.fill("#estate-name", `Estate ${suffix}`);
  await page.click("#create-estate-btn");
  await page.waitForFunction(() => document.querySelector("#selected-estate").value.length > 0, null, { timeout: 10000 });
  check("create estate via UI", true);

  await page.fill("#house-label", `A-${suffix}`);
  await page.click("#create-house-btn");
  await page.waitForFunction((s) => document.querySelector("#houses-list").textContent.includes(`A-${s}`), suffix, { timeout: 10000 });
  await page.click("#houses-list li[data-id]");
  check("create + select house via UI", true);

  await page.fill("#gw-hw-id", `HW-E2E-${suffix}`);
  await page.click("#create-gateway-btn");
  await page.waitForFunction(() => document.querySelector("#gateway-info").textContent.includes("claim_code="), null, { timeout: 10000 });
  check("create gateway shows one-time claim code", true);
  await page.click("#claim-gateway-btn");
  await page.waitForFunction(() => document.querySelector("#gateway-info").textContent.includes("claimed"), null, { timeout: 10000 });
  check("claim gateway via UI", true);

  await page.selectOption("#device-type", "light");
  await page.fill("#device-name", "Lampu E2E");
  await page.fill("#device-mac", "AA:BB:CC:DD:EE:01");
  await page.click("#create-device-btn");
  await page.waitForFunction(() => document.querySelector("#devices-list").textContent.includes("Lampu E2E"), null, { timeout: 10000 });
  await page.click("#devices-list li[data-id]");
  check("create light device via UI", true);

  await page.fill("#cmd-action", "SET");
  await page.click("#send-command-btn");
  await page.waitForFunction(() => /status=(pending|ok|error|timeout|expired)/.test(document.querySelector("#command-status").textContent), null, { timeout: 10000 });
  check("send command via UI reaches backend", true);
} catch (e) {
  check(`e2e flow completed (${e.message})`, false);
} finally {
  await page.screenshot({ path: "last-run.png", fullPage: true }).catch(() => {});
  await browser.close();
}
console.log(fails.length ? `E2E FAILURES: ${fails.join(", ")}` : "E2E ALL PASS");
process.exit(fails.length ? 1 : 0);
