import { chromium } from "playwright";

const BASE = process.env.WEB_BASE || "http://127.0.0.1:4173";
const suffix = Math.random().toString(36).slice(2, 8);
const email = `e2e-${suffix}@example.test`;
const houseLabel = `A-${suffix}`;

const browser = await chromium.launch();
const ctx = await browser.newContext({ ignoreHTTPSErrors: true }); // Caddy internal CA in local stack
const page = await ctx.newPage();
const fails = [];
const check = (name, ok) => { console.log(`${ok ? "PASS" : "FAIL"}  ${name}`); if (!ok) fails.push(name); };

try {
  await page.goto(BASE);
  await page.fill("[data-testid=login-email]", email);
  await page.fill("[data-testid=login-name]", "E2E User");
  await page.fill("[data-testid=login-password]", "password123");
  await page.click("[data-testid=btn-register]");
  await page.waitForSelector("text=Dashboard", { timeout: 15000 });
  check("register + auto login opens Laravel Rust dashboard", true);

  await page.fill("[data-testid=estate-name]", `Estate ${suffix}`);
  await page.click("[data-testid=btn-create-estate]");
  await page.waitForFunction(
    () => document.body.innerText.includes("Estate dibuat") || /Estate [0-9a-f-]{8,}/.test(document.body.innerText),
    null, { timeout: 10000 },
  );
  check("create estate via UI", true);

  await page.fill("[data-testid=house-label]", houseLabel);
  await page.click("[data-testid=btn-create-house]");
  await page.waitForFunction((label) => document.body.innerText.includes(label), houseLabel, { timeout: 10000 });
  await page.locator("button", { hasText: houseLabel }).first().click();
  check("create + select house via UI", true);

  await page.fill("[data-testid=hw-id]", `HW-E2E-${suffix}`);
  await page.click("[data-testid=btn-create-gateway]");
  await page.waitForFunction(() => document.body.innerText.includes("claim code"), null, { timeout: 10000 });
  check("create gateway shows one-time claim code", true);
  await page.click("[data-testid=btn-claim-gateway]");
  await page.waitForFunction(() => document.body.innerText.includes("berhasil di-claim"), null, { timeout: 10000 });
  check("claim gateway via UI", true);

  await page.selectOption("[data-testid=device-type]", "light");
  await page.fill("[data-testid=device-name]", "Lampu E2E");
  await page.fill("[data-testid=device-mac]", "AA:BB:CC:DD:EE:01");
  await page.click("[data-testid=btn-create-device]");
  const card = page.locator("[data-testid=device-card]", { hasText: "Lampu E2E" });
  await card.waitFor({ timeout: 10000 });
  check("create light device card via UI", true);

  await card.getByRole("button", { name: "Kirim" }).click();
  await page.waitForFunction(
    () => /pending|ok|epsilon|timeout/.test(document.querySelector("[data-testid=device-card]")?.innerText || ""),
    null, { timeout: 10000 },
  );
  check("send light command from card, status pill updates", true);
} catch (e) {
  check(`e2e flow completed (${e.message})`, false);
} finally {
  await page.screenshot({ path: "last-run.png", fullPage: true }).catch(() => {});
  await browser.close();
}
console.log(fails.length ? `E2E FAILURES: ${fails.join(", ")}` : "E2E ALL PASS");
process.exit(fails.length ? 1 : 0);
