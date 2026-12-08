import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";

// #206 (owner, 7.12.2026): a Map line keeps its label (its latency) only
// where it fits, off every box and every other label. The lines in trouble
// go first and always keep theirs; then the lines of the box pointed at or
// chosen; then the rest. A small view keeps every label, a dense one only
// those that fit.
//
// The suite's namespace is a small rig. The dense one is the server's real
// /api/devices answer passed on with 16 more devices, each subscribed to
// the next 5 (80 more lines), and its real /api/links answer with a figure
// for each of them (the test device's own, renamed); one of them has late
// packets. The page's own wasm lays them out and places the labels.
const DEVICE = "dc-e2e-device";
const N = 16;
const K = 5;
const name = (i: number) => `dc-e2e-rig-${String(i).padStart(2, "0")}`;
// The one line in trouble: rig-01 → rig-00.
const BAD = { from: name(1), to: name(0) };

function watch(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

const map = (page: Page) => page.getByTestId("map");
const edges = (page: Page) => map(page).locator('[data-testid="map-edge"]');

// Lines and the labels drawn on them, read in one go: the drawing is
// replaced whenever its data or the pointed box changes.
async function lines(page: Page): Promise<{ from: string; to: string; label: boolean }[]> {
  return map(page)
    .locator('[data-testid="map-edge"]')
    .evaluateAll((es) =>
      es.map((e) => ({
        from: e.getAttribute("data-from") ?? "",
        to: e.getAttribute("data-to") ?? "",
        label: e.querySelector(":scope > g.lbl") !== null,
      })),
    );
}

async function measured(page: Page) {
  await expect
    .poll(async () => (await page.request.get("/api/links").then((r) => r.json())).links.some((l: any) => l.from === DEVICE && l.to === DEVICE), {
      timeout: 40_000,
    })
    .toBe(true);
}

test("a small view keeps every line's label", async ({ page }) => {
  const msgs = watch(page);
  await measured(page);
  await page.goto("/#map");
  const own = map(page).locator(`[data-testid="map-edge"][data-from="${DEVICE}"][data-to="${DEVICE}"]`);
  await expect(own.locator("g.lbl text")).toContainText("ms", { timeout: 40_000 });
  // The bridge test device's two delays come once it is read.
  await expect.poll(async () => (await lines(page)).length, { timeout: 40_000 }).toBeGreaterThanOrEqual(3);
  const all = await lines(page);
  expect(all.filter((l) => !l.label)).toEqual([]);
  expect(msgs).toEqual([]);
});

test("a dense view keeps the trouble label and drops some; pointing at a box brings its lines' labels back", async ({ page }) => {
  const msgs = watch(page);
  await measured(page);
  await page.route("**/api/devices", async (route) => {
    const res = await route.fetch();
    const body = await res.json();
    const own = body.devices.find((d: any) => d.name === DEVICE);
    const rx0 = own.channels.rx[0];
    const tx = own.channels.tx.slice(0, 2);
    for (let i = 0; i < N; i++) {
      const d = structuredClone(own);
      d.name = name(i);
      d.address = `10.199.9.${10 + i}:4440`;
      d.info = null;
      d.clock = null;
      d.network = null;
      d.carriage = [];
      d.channels = {
        tx: structuredClone(tx),
        rx: Array.from({ length: K }, (_, j) => ({
          ...structuredClone(rx0),
          channel: j + 1,
          label: `In ${j + 1}`,
          source: { channel: tx[0].label, device: name((i + j + 1) % N) },
        })),
      };
      body.devices.push(d);
    }
    await route.fulfill({ response: res, json: body });
  });
  await page.route("**/api/links", async (route) => {
    const res = await route.fetch();
    const body = await res.json();
    const own = body.links.find((l: any) => l.from === DEVICE && l.to === DEVICE);
    for (let i = 0; i < N; i++) {
      for (let j = 1; j <= K; j++) {
        const l = structuredClone(own);
        l.from = name((i + j) % N);
        l.to = name(i);
        const late = l.from === BAD.from && l.to === BAD.to ? 3 : 0;
        for (const k of ["late_5m", "late_1h", "late_3h", "late_6h", "late_s_5m", "late_s_1h", "late_s_3h", "late_s_6h"]) l[k] = late;
        body.links.push(l);
      }
    }
    await route.fulfill({ response: res, json: body });
  });

  await page.goto("/#map");
  const bad = map(page).locator(`[data-testid="map-edge"][data-from="${BAD.from}"][data-to="${BAD.to}"]`);
  await expect(bad).toHaveAttribute("data-state", "bad", { timeout: 40_000 });
  await expect.poll(async () => (await lines(page)).filter((l) => l.from.startsWith("dc-e2e-rig-")).length, { timeout: 30_000 }).toBe(N * K);

  // Dense: the trouble label stays, some others give way.
  await expect(bad.locator("g.lbl text")).toContainText("late");
  const calm = await lines(page);
  const dropped = calm.filter((l) => !l.label);
  expect(dropped.length).toBeGreaterThan(0);
  expect(calm.filter((l) => l.label).length).toBeGreaterThan(0);

  // Pointing at a box whose line lost its label: every line of that box
  // comes forward with its label; the trouble label stays.
  const box = dropped.find((l) => l.to.startsWith("dc-e2e-rig-"))!.to;
  const mine = (l: { from: string; to: string }) => l.from === box || l.to === box;
  await map(page).locator(`g.node[data-node="${box}"]`).hover();
  await expect(map(page).locator("svg.map")).toHaveClass(/\bfocus-on\b/);
  await expect.poll(async () => (await lines(page)).filter((l) => mine(l) && !l.label).length).toBe(0);
  const pointed = await lines(page);
  expect(pointed.filter(mine).length).toBe(K + K);
  await expect(map(page).locator('[data-testid="map-edge"].focus')).toHaveCount(K + K);
  await expect(bad.locator("g.lbl")).toHaveCount(1);

  // The pointer away: the view as it was.
  await page.mouse.move(2, 2);
  await expect(map(page).locator("svg.map")).not.toHaveClass(/\bfocus-on\b/);
  await expect.poll(async () => (await lines(page)).filter((l) => !l.label).length).toBe(dropped.length);
  expect(msgs).toEqual([]);
});
