import { test, expect, type ConsoleMessage, type Locator, type Page } from "@playwright/test";
import { SERVICE, allProblems, asPerson, nav, noLosses, problem } from "../env";

// The lean UI (#221, mockup v2 approved 9.12.2026): the every-day pages on
// top of the menu, the rest under a closed "Advanced"; the Map's strip shows
// Connections and Clock, any other tile only in trouble; the Map's bar has
// no Schema / Links / Devices (the tables are the menu's "Map as tables");
// the panel under the Map shows the chosen line's or box's live channel
// meters under the chart and folds its tables under "Details". Every moved
// control keeps its testid and its use count (#200).
const DEVICE = "dc-e2e-device";

function watchConsole(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

type Use = { control: string; value: string; count: number };
const uses = async (page: Page, control: string) =>
  ((await (await page.request.get("/api/usage")).json()).controls as Use[])
    .filter((c) => c.control === control)
    .reduce((n, c) => n + c.count, 0);

test("the menu: every-day pages on top, the rest under a closed Advanced, each page where it was and counted", async ({ page }) => {
  test.setTimeout(90_000);
  const msgs = watchConsole(page);
  // Its uses are counted: a person's browser (#223).
  await asPerson(page);
  const moved = ["tab-switches", "tab-map-tables", "tab-clock", "tab-network", "tab-changes", "tab-map", "menu-advanced-open"];
  const before = new Map<string, number>();
  for (const c of moved) before.set(c, await uses(page, c));

  await page.goto("/#map");
  await expect(page.getByTestId("map")).toBeVisible({ timeout: 30_000 });
  await page.getByTestId("menu-button").click();
  for (const slug of ["map", "routing", "meters", "switches", "scenes", "events"]) {
    await expect(page.getByTestId(`tab-${slug}`), slug).toBeVisible();
  }
  // Closed on an every-day page: its pages are behind its head.
  const advanced = page.getByTestId("menu-advanced");
  await expect(advanced).not.toHaveAttribute("open");
  for (const slug of ["map-tables", "clock", "network", "changes", "rig-test"]) {
    await expect(page.getByTestId(`tab-${slug}`), slug).toBeHidden();
  }
  await page.getByTestId("menu-advanced-open").click();
  await expect(page.getByTestId("tab-clock")).toBeVisible();
  await page.getByTestId("menu-scrim").click();

  // Switches: an every-day page of its own, out of the Network page.
  await nav(page, "switches");
  await expect(page).toHaveURL(/#switches$/);
  await expect(page.locator(".page-head h1")).toHaveText("Switches");
  await expect(page.getByTestId("sw-page").getByTestId("sw-summary")).toBeVisible({ timeout: 30_000 });
  await expect(page.getByTestId("tab-switches")).toHaveClass(/\bon\b/);

  // Network keeps its other parts; its old address still opens it, and
  // the "Advanced" group is open while one of its pages shows.
  await nav(page, "network");
  await expect(page).toHaveURL(/#network$/);
  await expect(page.locator(".page-head h1")).toHaveText("Network");
  await expect(page.locator('[data-testid="part"][data-part="links"]')).toBeVisible({ timeout: 30_000 });
  await expect(page.locator('[data-testid="part"][data-part="switches"]')).toHaveCount(0);
  await expect(advanced).toHaveAttribute("open", "");
  await expect(page.getByTestId("tab-network")).toHaveClass(/\bon\b/);
  await page.goto("/#network");
  await expect(page.locator(".page-head h1")).toHaveText("Network");
  await nav(page, "clock");
  await expect(page).toHaveURL(/#clock$/);
  await nav(page, "changes");
  await expect(page).toHaveURL(/#changes$/);

  // The Map as tables: the Links table, Links | Devices in the bar, the
  // drawing's line in the menu off; the menu's Map is the drawing again.
  await nav(page, "map-tables");
  await expect(page).toHaveURL(/#map\/links$/);
  await expect(page.getByTestId("map-links-panel")).toBeVisible();
  await expect(page.getByTestId("map-view").locator("button")).toHaveText(["Links", "Devices"]);
  await expect(page.getByTestId("map-view-links")).toHaveClass(/\bon\b/);
  await expect(page.getByTestId("tab-map-tables")).toHaveClass(/\bon\b/);
  await expect(page.getByTestId("tab-map")).not.toHaveClass(/\bon\b/);
  await page.getByTestId("map-view-devices").click();
  await expect(page.getByTestId("map-devices-panel")).toBeVisible();
  await nav(page, "map");
  await expect(page).toHaveURL(/#map$/);
  await expect(page.getByTestId("map").locator("svg.map")).toBeVisible();
  await expect(page.getByTestId("map-view")).toHaveCount(0);
  await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
  // Back on an every-day page, the group closes again.
  await page.getByTestId("menu-button").click();
  await expect(advanced).not.toHaveAttribute("open");
  await page.getByTestId("menu-scrim").click();
  // From the tables to another page, then a device's link back to the
  // Map: the drawing, never the table left behind.
  await nav(page, "map-tables");
  await expect(page.getByTestId("map-links-panel")).toBeVisible();
  await nav(page, "meters");
  await page.locator(`[data-testid="mtr-device"][data-name="${DEVICE}"]`).click();
  await page.getByTestId("mtr-head").getByTestId("dev-link").click();
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  await expect(page.getByTestId("map").locator("svg.map")).toBeVisible();
  await expect(page.getByTestId("map-view")).toHaveCount(0);
  await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);

  // Each use reached the record (#200), under the testid it always had.
  for (const c of moved) {
    await expect.poll(() => uses(page, c), { timeout: 15_000, message: c }).toBeGreaterThan(before.get(c)!);
  }
  expect(msgs).toEqual([]);
});

test("the strip says what is wrong in whole words, each a link to it, and nothing that is fine", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs = watchConsole(page);
  await noLosses(page);
  await allProblems(page);
  await page.goto("/#map");
  const strip = page.getByTestId("map-tiles-top");
  // Nothing fine is said (#345): no entry of the strip is a good one, and a
  // device that answers is not in it.
  // (The silent dsync stand-in is said once it has been silent a minute.)
  await expect(strip.getByTestId("tile-clock")).toBeVisible({ timeout: 100_000 });
  const good = async () => strip.locator("a.tile").evaluateAll((l) => l.filter((t) => t.classList.contains("ok")).map((t) => (t as HTMLElement).dataset.testid));
  expect(await good()).toEqual([]);
  // (The clock's entry may name the silent dsync stand-in: only the device's
  // own entry is looked at.)
  const silent = problem(page, DEVICE).filter({ hasText: "not answering" });
  await expect(silent).toHaveCount(0);

  // A device that does not answer: the strip names it (warn) and opens it;
  // the server's real answer, that one device's error set.
  await page.route("**/api/devices", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    const dev = json.devices.find((d: { name: string }) => d.name === DEVICE);
    dev.error = "e2e: not answering";
    await route.fulfill({ response, json });
  });
  const tile = problem(page, DEVICE);
  await expect(tile).toContainText("not answering", { timeout: 15_000 });
  await expect(tile).toHaveClass(/\bwarn\b/);
  await expect(tile).toHaveAttribute("href", `#map/device/${DEVICE}`);
  await expect(page.getByTestId("map").locator(`[data-testid="map-node"][data-node="${DEVICE}"]`).getByTestId("map-node-silent")).toHaveText("not answering");
  // An entry appearing before it would move it under the pointer: the
  // click goes to the element itself (as leg.spec.ts).
  await tile.dispatchEvent("click");
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  await expect(page.getByTestId("map-title")).toHaveText(DEVICE);
  // Answering again: the entry goes.
  await page.unroute("**/api/devices");
  await page.goto("/#map");
  await expect(silent).toHaveCount(0, { timeout: 15_000 });

  // Each other trouble in its words, with its way to it: the server's real
  // answers passed on with one figure changed.
  const own = `${DEVICE} → ${DEVICE}`;
  const forced: { path: string; change: (json: any) => void; entry: Locator; cls: RegExp; words: RegExp; href: string }[] = [
    {
      path: "**/api/devices",
      change: (j) => {
        const d = j.devices.find((x: any) => x.name === DEVICE);
        d.network[0].link_mbit = 100;
      },
      entry: strip.getByTestId("tile-network"),
      cls: /\bwarn\b/,
      words: new RegExp(`^link slow or down: .*${DEVICE}`),
      href: "#network",
    },
    {
      path: "**/api/devices",
      change: (j) => {
        const d = j.devices.find((x: any) => x.name === DEVICE);
        d.channels.rx.find((x: any) => x.source).state = "pending";
      },
      entry: problem(page, own),
      cls: /\b(warn|bad)\b/,
      words: /not received: Mix L/,
      href: `#map/link/${DEVICE}/${DEVICE}`,
    },
    {
      path: "**/api/links",
      change: (j) => {
        // The Map's time opens on 5 min (#235); the hour holds them too.
        j.bridges[0].to_asio_underruns_5m = 5;
        j.bridges[0].to_asio_underruns_1h = Math.max(j.bridges[0].to_asio_underruns_1h, 5);
      },
      entry: problem(page, "dc-e2e-bridge → SoundGrid"),
      cls: /\bbad\b/,
      words: /^5 underruns$/,
      href: "#map/bridge/dc-e2e-bridge/to-asio",
    },
    {
      path: "**/api/mdns",
      change: (j) => {
        // Before the meter's first minute is over there is none yet.
        j.minute ??= { at: Math.floor(Date.now() / 1000), per_s: 999, top: [], over_cap: [], browsers: [] };
        j.minute.over_cap = [{ source: "10.199.0.250", devices: [], per_s: 999 }];
      },
      entry: strip.getByTestId("tile-mdns"),
      cls: /\bbad\b/,
      words: /^flood: 10\.199\.0\.250 .*over the cap of 50\/s$/,
      href: "#network",
    },
  ];
  for (const f of forced) {
    await page.route(f.path, async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      f.change(json);
      await route.fulfill({ response, json });
    });
    const what = String(f.words);
    await expect(f.entry.locator(".tile-value"), what).toHaveText(f.words, { timeout: 30_000 });
    await expect(f.entry, what).toHaveClass(f.cls);
    await expect(f.entry, what).toHaveAttribute("href", f.href);
    await page.unroute(f.path);
  }
  expect(msgs).toEqual([]);
});

test("the panel: a chosen line's and a chosen box's live channel meters under the chart, the tables under a closed Details", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs = watchConsole(page);
  // Its uses are counted: a person's browser (#223).
  await asPerson(page);
  await page.setViewportSize({ width: 1280, height: 900 });
  let levels = 0;
  page.on("request", (r) => {
    if (r.url().includes("/api/levels?")) levels += 1;
  });
  const api = await (await page.request.get("/api/devices")).json();
  const dev = api.devices.find((d: { name: string }) => d.name === DEVICE);
  // What the device's own line carries: its RX channels subscribed to its
  // own TX, each with the TX channel it takes.
  const carried = dev.channels.rx.filter((r: any) => r.source?.device === DEVICE);
  expect(carried.length).toBeGreaterThan(0);
  const txNo = (label: string) => dev.channels.tx.find((t: any) => t.label === label).channel;
  const before = await uses(page, "map-details-open");

  await page.goto(`/#map/link/${DEVICE}/${DEVICE}`);
  const detail = page.getByTestId("map-detail");
  await expect(detail.getByTestId("map-title")).toHaveText(`${DEVICE} → ${DEVICE}`, { timeout: 30_000 });
  const meters = detail.getByTestId("map-meters");
  const tx = meters.getByTestId("map-meters-tx");
  const rx = meters.getByTestId("map-meters-rx");
  await expect(tx).toHaveAttribute("data-device", DEVICE);
  await expect(tx.locator("h3")).toHaveText(`${DEVICE} · sends`);
  await expect(rx.locator("h3")).toHaveText(`${DEVICE} · receives`);
  // The source's TX beside the receiver's RX, row by row.
  await expect(tx.locator(".mlabel")).toHaveText(carried.map((r: any) => `${txNo(r.source.channel)} · ${r.source.channel}`));
  await expect(rx.locator(".mlabel")).toHaveText(carried.map((r: any) => `${r.channel} · ${r.label}`));
  // Both in one look: the chart above still grows while the page loads, so
  // two questions one after the other measure two layouts (CI run
  // 52159839303: side by side, 126 px apart in height).
  const [a, b] = await meters.evaluate((root) =>
    ["map-meters-tx", "map-meters-rx"].map((id) => {
      const r = root.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
      return { x: r.x, y: r.y, width: r.width };
    }),
  );
  expect(b.x).toBeGreaterThan(a.x + a.width - 1);
  expect(Math.abs(a.y - b.y)).toBeLessThan(2);
  // Live: the frames' levels (dstack's device sends silence, -126 dBFS).
  for (const col of [tx, rx]) {
    await expect(col.getByTestId("map-meter-value").first()).toHaveText(/^(< -60 dB|-?\d+\.\d dB|muted|CLIP)$/, { timeout: 15_000 });
  }
  const server = await (await page.request.get(`/api/meters/${DEVICE}`)).json();
  expect(server.tx[0].dbfs).toBe(-126);
  // Under the chart, before the tables; the tables under a closed Details.
  const order = await detail.evaluate((root) =>
    ["map-chart", "map-meters", "map-details", "map-actions"].map((id) => root.querySelector(`[data-testid="${id}"]`)),
  );
  expect(order.every((e) => e !== null)).toBe(true);
  const follows = await detail.evaluate((root) => {
    const q = (id: string) => root.querySelector(`[data-testid="${id}"]`)!;
    const after = (x: string, y: string) => !!(q(x).compareDocumentPosition(q(y)) & Node.DOCUMENT_POSITION_FOLLOWING);
    return [after("map-chart", "map-meters"), after("map-meters", "map-details"), after("map-details", "map-actions")];
  });
  expect(follows).toEqual([true, true, true]);
  const details = detail.getByTestId("map-details");
  await expect(details).not.toHaveAttribute("open");
  await expect(detail.getByTestId("map-flows")).toBeHidden();
  await detail.getByTestId("map-details-open").click();
  await expect(details).toHaveAttribute("open", "");
  await expect(detail.getByTestId("map-flows")).toBeVisible({ timeout: 20_000 });
  await detail.getByTestId("map-details-open").click();
  await expect(details).not.toHaveAttribute("open");
  await expect.poll(() => uses(page, "map-details-open"), { timeout: 15_000 }).toBeGreaterThanOrEqual(before + 2);

  // A box: all its channels, TX and RX.
  await page.goto(`/#map/device/${DEVICE}`);
  await expect(detail.getByTestId("map-title")).toHaveText(DEVICE, { timeout: 30_000 });
  await expect(tx.locator(".mlabel")).toHaveText(dev.channels.tx.map((t: any) => `${t.channel} · ${t.label}`));
  await expect(rx.locator(".mlabel")).toHaveText(dev.channels.rx.map((r: any) => `${r.channel} · ${r.label}`));
  await expect(tx.getByTestId("map-meter-value").first()).toHaveText(/^(< -60 dB|-?\d+\.\d dB|muted|CLIP)$/, { timeout: 15_000 });

  // A rig service has no Dante channels: no meters.
  await page.goto(`/#map/service/${encodeURIComponent(SERVICE.at)}`);
  await expect(detail.getByTestId("map-title")).toContainText("e2e-display", { timeout: 30_000 });
  await expect(detail.getByTestId("map-meters")).toHaveCount(0);

  // Asked only while something is chosen: nothing chosen (the worst line
  // shows by itself), no meters and no levels asked.
  await page.goto(`/#map/device/${DEVICE}`);
  await expect(tx.getByTestId("map-meter-value").first()).not.toHaveText("–", { timeout: 15_000 });
  await page.goto("/#map");
  await expect(page.getByTestId("map-auto")).toBeVisible({ timeout: 30_000 });
  await expect(detail.getByTestId("map-meters")).toHaveCount(0);
  await page.waitForTimeout(700);
  const quiet = levels;
  await page.waitForTimeout(2000);
  expect(levels).toBe(quiet);
  // Chosen again: asked again.
  await page.goto(`/#map/device/${DEVICE}`);
  await expect.poll(() => levels, { timeout: 10_000 }).toBeGreaterThan(quiet);
  expect(msgs).toEqual([]);
});
