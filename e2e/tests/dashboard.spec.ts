import { test, expect, type ConsoleMessage } from "@playwright/test";

const VERSION_RE = /^v\d+\.\d+\.\d+(-dev\.\d+)?(\s\([0-9a-f]{7}\))?$/;

test.describe("dashboard", () => {
  let console_msgs: string[];

  test.beforeEach(async ({ page }) => {
    console_msgs = [];
    page.on("console", (m: ConsoleMessage) => {
      if (m.type() === "error" || m.type() === "warning") console_msgs.push(`${m.type()}: ${m.text()}`);
    });
    page.on("pageerror", (e) => console_msgs.push(`pageerror: ${e.message}`));
  });

  test("shows the build version, same as the server's /api/version", async ({ page }) => {
    await page.goto("/");
    const label = page.getByTestId("version");
    await expect(label).toBeVisible();
    const shown = (await label.textContent())?.trim() ?? "";
    expect(shown).toMatch(VERSION_RE);
    const api = await page.evaluate(() => fetch("/api/version").then((r) => r.text()));
    expect(shown).toBe(api.trim());
    expect(console_msgs).toEqual([]);
  });


  test("version label is visible on a client-side route too", async ({ page }) => {
    await page.goto("/devices");
    await expect(page.getByTestId("version")).toHaveText(VERSION_RE);
    expect(console_msgs).toEqual([]);
  });

  // One brace too many in style.css took the rule after it, every panel's
  // frame, for a month (#259): the browser says nothing about a dropped rule.
  test("a panel has its frame: a border, its own surface, room inside and below", async ({ page }) => {
    await page.goto("/#rig-test");
    const panel = page.getByTestId("rigtest-start-panel");
    await expect(panel).toBeVisible({ timeout: 30_000 });
    const look = await panel.evaluate((e) => {
      const s = getComputedStyle(e);
      return {
        border: `${s.borderTopStyle} ${s.borderTopWidth}`,
        surface: s.backgroundColor !== getComputedStyle(document.body).backgroundColor,
        inside: parseFloat(s.paddingLeft),
        below: parseFloat(s.marginBottom),
      };
    });
    expect(look.border).toBe("solid 1px");
    expect(look.surface).toBe(true);
    expect(look.inside).toBeGreaterThan(8);
    expect(look.below).toBeGreaterThan(8);
    expect(console_msgs).toEqual([]);
  });

  test("is an installable PWA: manifest and active service worker", async ({ page }) => {
    await page.goto("/");
    const href = await page.locator('link[rel="manifest"]').getAttribute("href");
    expect(href).toBe("/manifest.webmanifest");
    const manifest = await page.evaluate((u) => fetch(u).then((r) => r.json()), href!);
    expect(manifest.name).toBe("dcontroller");
    expect(manifest.display).toBe("standalone");
    expect(manifest.start_url).toBe("/");
    expect(manifest.icons.length).toBeGreaterThan(0);
    const scope = await page.evaluate(async () => (await navigator.serviceWorker.ready).scope);
    expect(scope).toBe(new URL("/", page.url()).href);
    expect(console_msgs).toEqual([]);
  });

  test("service worker serves the shell offline and never caches /api", async ({ page, context }) => {
    await page.goto("/");
    await page.evaluate(() => navigator.serviceWorker.ready);
    // Second load goes through the now-controlling worker, which fills the cache.
    await page.reload();
    await expect(page.getByTestId("version")).toHaveText(VERSION_RE);
    expect(await page.evaluate(() => navigator.serviceWorker.controller !== null)).toBe(true);
    await page.evaluate(() => fetch("/api/version").then((r) => r.text()));
    const online = (await page.getByTestId("version").textContent())?.trim();

    expect(console_msgs).toEqual([]);

    await context.setOffline(true);
    // Proof the network is down for the page: /api/ bypasses the worker, so it must fail.
    const probe = await page.evaluate(() =>
      fetch("/api/version").then(() => "reached", () => "rejected"),
    );
    expect(probe).toBe("rejected");
    const reloaded = await page.reload();
    expect(reloaded?.fromServiceWorker()).toBe(true);
    await expect(page.getByTestId("version")).toHaveText(online!);
    const cachedPaths = await page.evaluate(async () => {
      const c = await caches.open("dcontroller-v1");
      return (await c.keys()).map((r) => new URL(r.url).pathname);
    });
    expect(cachedPaths).toContain("/");
    expect(cachedPaths.filter((p) => p.startsWith("/api/"))).toEqual([]);
    await context.setOffline(false);
    // The only console line allowed offline is the probe's own failed request.
    const probeLine = /Failed to load resource: net::ERR_INTERNET_DISCONNECTED/;
    expect(console_msgs.filter((m) => !probeLine.test(m))).toEqual([]);
  });
});

test.describe("a deploy reaches an open page", () => {
  // page.route sees the app's own requests only without the service worker.
  test.use({ serviceWorkers: "block" });
  let console_msgs: string[];

  test.beforeEach(async ({ page }) => {
    console_msgs = [];
    page.on("console", (m: ConsoleMessage) => {
      if (m.type() === "error" || m.type() === "warning") console_msgs.push(`${m.type()}: ${m.text()}`);
    });
    page.on("pageerror", (e) => console_msgs.push(`pageerror: ${e.message}`));
  });

    test("an open page loads the new app by itself when the server's version changes", async ({ page }) => {
    // The page asks every 15 s: one answer equal, then one new.
    test.setTimeout(70_000);
      await page.goto("/#routing");
      await expect(page.getByTestId("version")).toHaveText(VERSION_RE);
      const own = (await page.getByTestId("version").textContent())!.trim();
      let loads = 0;
      page.on("load", () => loads++);
      // Same version: the page stays.
      await page.waitForResponse((r) => r.url().endsWith("/api/version"), { timeout: 20_000 });
      await page.waitForTimeout(1_000);
      expect(loads).toBe(0);
      // A deploy: the server answers another version (simulated, as no
      // second build runs in the test), and the page reloads.
      await page.route("**/api/version", (r) => r.fulfill({ status: 200, contentType: "text/plain", body: "v9.9.9 (0000000)\n" }));
      await expect.poll(() => loads, { timeout: 25_000 }).toBeGreaterThan(0);
      await page.unroute("**/api/version");
      await expect(page.getByTestId("version")).toHaveText(own);
      await expect(page).toHaveURL(/#routing$/);
      // Playwright itself says it blocked the worker; anything else is the app's.
      const blocked = "warning: Service Worker registration blocked by Playwright";
      expect(console_msgs.filter((m) => m !== blocked)).toEqual([]);
    });
});
