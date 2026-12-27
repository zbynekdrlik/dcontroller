import { test, expect, type ConsoleMessage } from "@playwright/test";
import { nav } from "../env";

// The Overview and Devices pages live on the Map (#130): the menu has
// neither, their links land on the Map, and the Map's Links table carries
// the Overview's late seconds.
const DEVICE = "dc-e2e-device";

test("the old pages' links land on the Map, which holds what they showed", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  await page.goto("/#overview");
  await expect(page).toHaveURL(/#map$/);
  await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
  await expect(page.locator(".page-head h1")).toHaveText("Map");
  await expect(page.getByTestId("tab-overview")).toHaveCount(0);
  await expect(page.getByTestId("tab-devices")).toHaveCount(0);
  // Every day, then the "Advanced" group (#221, mockup v2).
  await expect(page.locator(".nav-item")).toHaveText(["Map", "Routing", "Meters", "Switches", "Scenes", "Events", "Map as tables", "Clock", "Network", "Changes", "Rig test"]);

  // The Links table: the device's own connection with its late seconds,
  // the figure the server counts for it.
  await nav(page, "map-tables");
  await expect(page.getByTestId("map-view-links")).toHaveClass(/\bon\b/);
  const row = page.locator(`[data-testid="map-links"] [data-edge="#map/link/${DEVICE}/${DEVICE}"]`);
  await expect(row).toBeVisible({ timeout: 40_000 });
  // The Map's time opens on 5 min (#235): the table speaks of it.
  await expect(page.getByTestId("map-links").locator("thead")).toContainText("Late seconds 5 min");
  // One word for one thing (#123): late packets, as on every other page.
  await expect(page.getByTestId("map-links").locator("thead")).toContainText("Late packets 5 min");
  await expect(page.getByTestId("map-links").locator("thead")).not.toContainText("Lost");
  // The line comes from the subscriptions at once; its figures once the
  // recorder has a few seconds of the window.
  const own = async () =>
    (await page.request.get("/api/links").then((r) => r.json())).links.find(
      (l: any) => l.from === DEVICE && l.to === DEVICE,
    );
  await expect.poll(async () => typeof (await own())?.late_s_5m, { timeout: 40_000 }).toBe("number");
  // The page reads the figures on its own 10 s poll.
  await expect(row.getByTestId("late-seconds")).toHaveText(/^\d[\d ]*$/, { timeout: 30_000 });

  // A Devices link lands on the Map's device table; one device's link (and
  // an old latency link) on that device's detail, with its chart.
  await page.goto("/#devices");
  await expect(page).toHaveURL(/#map\/devices$/);
  await expect(page.getByTestId("map-devices")).toBeVisible({ timeout: 30_000 });
  await expect(page.getByTestId("map-view-devices")).toHaveClass(/\bon\b/);

  await page.goto(`/#devices/${DEVICE}`);
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  await expect(page.getByTestId("map-title")).toHaveText(DEVICE, { timeout: 30_000 });
  await expect(page.getByTestId("map-chart")).toBeVisible({ timeout: 40_000 });
  await expect(page.getByTestId("map-chart").locator("canvas").first()).toBeVisible();
  await expect(page.getByTestId("map-device-body").getByTestId("rename-device")).toBeVisible();

  await page.goto(`/#latency/${DEVICE}`);
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  await expect(page.getByTestId("map-title")).toHaveText(DEVICE);

  // The Devices tile (shown only while a device does not answer, #221)
  // opens the device table: `lean.spec.ts`.
  expect(msgs).toEqual([]);
});

// #200 follow-up: the Links table speaks of the window chosen in the Map's
// one time picker (5 min to 6 h, the owner's decision): the header names
// it and the cells carry that window's figures from /api/links.
test("the Links table follows the Map's time choice", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  await page.goto("/#map/links");
  const head = page.getByTestId("map-links").locator("thead");
  const row = page.locator(`[data-testid="map-links"] [data-edge="#map/link/${DEVICE}/${DEVICE}"]`);
  await expect(row).toBeVisible({ timeout: 40_000 });
  const own = async () =>
    (await page.request.get("/api/links").then((r) => r.json())).links.find(
      (l: any) => l.from === DEVICE && l.to === DEVICE,
    );
  await expect.poll(async () => typeof (await own())?.late_s_6h, { timeout: 40_000 }).toBe("number");
  // No day figure is left in the API (#200: 5 min to 6 h is enough).
  const l = await own();
  for (const gone of ["late_24h", "peak_24h_us", "latency_24h_us"]) expect(l).not.toHaveProperty(gone);
  const bridges = (await page.request.get("/api/links").then((r) => r.json())).bridges;
  for (const b of bridges) expect(b).not.toHaveProperty("to_asio_underruns_24h");

  const cell = (id: string) => row.getByTestId(id);
  const text = async (loc: ReturnType<typeof cell>) => (await loc.innerText()).replace(/\s/g, "");
  const windows: [number, string, string, string][] = [
    [21600, "6 h", "late_s_6h", "late_6h"],
    [300, "5 min", "late_s_5m", "late_5m"],
    [10800, "3 h", "late_s_3h", "late_3h"],
    [3600, "1 h", "late_s_1h", "late_1h"],
  ];
  for (const [secs, label, seconds, packets] of windows) {
    await page.locator(`[data-testid="map-range"][data-range="${secs}"]`).click();
    await expect(page.locator(`[data-testid="map-range"][data-range="${secs}"]`)).toHaveClass(/\bon\b/);
    await expect(head.getByTestId("links-head-late")).toHaveText(`Late packets ${label}`);
    await expect(head.getByTestId("links-head-late-s")).toHaveText(`Late seconds ${label}`);
    await expect(head.getByTestId("links-head-peak")).toHaveText(`Worst peak ${label}`);
    await expect(head).not.toContainText("24 h");
    // The cells hold the same window's figures as the server (polled: the
    // page reads /api/links on its own 10 s poll).
    await expect
      .poll(async () => (await text(cell("late-seconds"))) === String((await own())[seconds]), { timeout: 30_000 })
      .toBe(true);
    await expect
      .poll(async () => (await text(cell("late-packets"))) === String((await own())[packets]), { timeout: 30_000 })
      .toBe(true);
  }
  expect(msgs).toEqual([]);
});
