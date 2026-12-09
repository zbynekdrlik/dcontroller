import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { nav } from "../env";

// #200: one time choice on the Map (5 min, 1 h, 3 h, 6 h) sets both the
// colours' window and the chart's range; every control's use is recorded
// and /api/usage reports it per control.
const DEVICE = "dc-e2e-device";

function watchConsole(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

const range = (page: Page, s: number) => page.locator(`[data-testid="map-range"][data-range="${s}"]`);

test("the Map has one time choice of four ranges for its colours and its chart", async ({ page }) => {
  const msgs = watchConsole(page);
  await page.goto(`/#map/device/${DEVICE}`);
  await expect(page.getByTestId("map-chart").locator("canvas")).toBeVisible({ timeout: 30_000 });
  // One picker, exactly four ranges, the hour chosen; none under the chart.
  await expect(page.getByTestId("map-span")).toHaveCount(1);
  await expect(page.getByTestId("map-range")).toHaveText(["5 min", "1 h", "3 h", "6 h"]);
  await expect(range(page, 3600)).toHaveClass(/\bon\b/);
  await expect(page.getByTestId("map-detail").getByTestId("map-range")).toHaveCount(0);
  await expect(page.locator('[data-testid^="map-span-"]')).toHaveCount(0);

  for (const [secs, words] of [
    [10800, "in the last 3 hours"],
    [21600, "in the last 6 hours"],
    [300, "in the last 5 minutes"],
  ] as const) {
    // The chart reads the range chosen...
    const read = page.waitForRequest((r) => {
      const u = new URL(r.url());
      if (!u.pathname.startsWith(`/api/history/${DEVICE}`)) return false;
      return Number(u.searchParams.get("to")) - Number(u.searchParams.get("from")) === secs;
    });
    await range(page, secs).click();
    await read;
    await expect(range(page, secs)).toHaveClass(/\bon\b/);
    await expect(page.getByTestId("map-chart").locator("canvas")).toBeVisible();
    // ...and the colours speak of the same window.
    await expect(page.locator(".legend")).toContainText(words);
  }
  await range(page, 3600).click();
  await expect(page.locator(".legend")).toContainText("in the last hour");
  expect(msgs).toEqual([]);
});

test("each control used shows in /api/usage per control and value", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs = watchConsole(page);
  type Row = { control: string; value: string; count: number; days: number; last: number };
  const controls = async (): Promise<Row[]> =>
    (await page.evaluate(() => fetch("/api/usage").then((r) => r.json()))).controls;
  const count = async (control: string, value: string) =>
    (await controls()).find((c) => c.control === control && c.value === value)?.count ?? 0;
  await page.goto("/#map");
  await expect(page.getByTestId("map-span")).toBeVisible({ timeout: 30_000 });
  // Earlier specs click the same controls: count from what is there now.
  const watched: [string, string, number][] = [
    ["map-range", "6 h", 1],
    ["map-range", "1 h", 1],
    // A toggle: the state each click turned it to.
    ["map-problems", "on", 1],
    ["map-problems", "off", 1],
    ["map-view-links", "Links", 1],
    // The menu's lines (#221): the Map's tables, back to the drawing.
    ["tab-map-tables", "", 1],
    ["tab-map", "", 1],
    ["map-find", "", 1],
  ];
  const before = new Map<string, number>();
  for (const [c, v] of watched) before.set(`${c}|${v}`, await count(c, v));
  await range(page, 21600).click();
  await range(page, 3600).click();
  await page.getByTestId("map-problems").click();
  await page.getByTestId("map-problems").click();
  await nav(page, "map-tables");
  await page.getByTestId("map-view-devices").click();
  await page.getByTestId("map-view-links").click();
  await nav(page, "map");
  // Typed text is a use of the box, never sent.
  await page.getByTestId("map-find").fill("secret words");
  await page.getByTestId("map-find").press("Enter");
  await page.getByTestId("map-find").fill("");
  for (const [c, v, n] of watched) {
    await expect
      .poll(() => count(c, v), { timeout: 15_000, message: `${c} ${v}` })
      .toBeGreaterThanOrEqual(before.get(`${c}|${v}`)! + n);
  }
  const all = await controls();
  expect(all.some((c) => c.value.includes("secret"))).toBe(false);
  const six = all.find((c) => c.control === "map-range" && c.value === "6 h")!;
  expect(six.days).toBe(1);
  expect(Math.abs(six.last - Date.now() / 1000)).toBeLessThan(120);
  // Kept a year (#200): asked for a year, the answer is a year's and holds
  // the same use; past a year it is clamped.
  const year = await (await page.request.get("/api/usage?days=365")).json();
  expect(year.days).toBe(365);
  expect(year.controls.some((c: any) => c.control === "map-range" && c.value === "6 h")).toBe(true);
  expect((await (await page.request.get("/api/usage?days=9999")).json()).days).toBe(365);

  // A zoom on a chart counts as the chart's use: the connection's chart,
  // once the recorder has its first samples.
  const zooms = await count("map-chart", "");
  const unzooms = await count("map-unzoom", "");
  await page.goto(`/#map/link/${DEVICE}/${DEVICE}`);
  await expect(page.getByTestId("map-flows").getByTestId("lat-source").first()).toBeAttached({ timeout: 30_000 });
  const over = page.getByTestId("map-chart").locator(".u-over");
  await expect(over).toBeVisible();
  await over.scrollIntoViewIfNeeded();
  const box = (await over.boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.5, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.9, box.y + box.height / 2, { steps: 8 });
  await page.mouse.up();
  await expect(page.getByTestId("map-unzoom")).toBeVisible();
  await page.getByTestId("map-unzoom").click();
  await expect.poll(() => count("map-chart", ""), { timeout: 15_000 }).toBeGreaterThanOrEqual(zooms + 1);
  await expect.poll(() => count("map-unzoom", ""), { timeout: 15_000 }).toBeGreaterThanOrEqual(unzooms + 1);

  // A choice whose label carries a count ("Changes made 3") records its
  // name; the Changes page lists the controls with the views.
  const made = await count("changes-made", "made");
  await page.goto("/#changes");
  await page.getByTestId("changes-made").click();
  await expect.poll(() => count("changes-made", "made"), { timeout: 15_000 }).toBeGreaterThanOrEqual(made + 1);
  await page.getByTestId("changes-usage").click();
  await expect(
    page.locator('[data-testid="usage-control"][data-control="map-range"][data-value="6 h"]'),
  ).toBeVisible({ timeout: 10_000 });
  expect(msgs).toEqual([]);
});
