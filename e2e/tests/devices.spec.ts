import { test, expect, type ConsoleMessage } from "@playwright/test";

// The device global-setup.ts runs: dstack's own Dante device binary. Its
// list and detail are on the Map since #130 (the Devices page is gone).
const DEVICE = "dc-e2e-device";

test.describe("devices", () => {
  let console_msgs: string[];

  test.beforeEach(async ({ page }) => {
    console_msgs = [];
    page.on("console", (m: ConsoleMessage) => {
      if (m.type() === "error" || m.type() === "warning") console_msgs.push(`${m.type()}: ${m.text()}`);
    });
    page.on("pageerror", (e) => console_msgs.push(`pageerror: ${e.message}`));
  });

  test("devices sort newest first, each saying when it joined the network", async ({ page }) => {
    await page.goto("/#map/devices");
    const row = page.locator(`[data-testid="map-device-row"][data-name="${DEVICE}"]`);
    await expect(row).toContainText("4 TX · 4 RX", { timeout: 30_000 });
    // Found in discovery's first sweep: it was there when dcontroller started.
    await expect(row).toContainText(/there at start \(/);
    const api = await page.evaluate(() => fetch("/api/devices").then((r) => r.json()));
    type D = { name: string; seen_at: number };
    const names = (l: D[]) => l.map((d) => d.name);
    const shown = () =>
      page.locator('[data-testid="map-device-row"]').evaluateAll((l) => l.map((e) => (e as HTMLElement).dataset.name));
    expect(api.devices.every((d: D) => d.seen_at >= api.started_at)).toBe(true);
    // By name first (the server's order), newest first on a click.
    await expect(page.getByTestId("map-sort-name")).toHaveClass(/\bon\b/);
    expect(await shown()).toEqual(names(api.devices));
    await page.getByTestId("map-sort-newest").click();
    await expect(page.getByTestId("map-sort-newest")).toHaveClass(/\bon\b/);
    const newest = [...api.devices].sort(
      (a: D, b: D) => b.seen_at - a.seen_at || a.name.toLowerCase().localeCompare(b.name.toLowerCase()),
    );
    expect(await shown()).toEqual(names(newest));
    // The choice survives the device poll's rebuild.
    await page.waitForResponse((r) => r.url().endsWith("/api/devices"));
    await expect(page.getByTestId("map-sort-newest")).toHaveClass(/\bon\b/);
    expect(console_msgs).toEqual([]);
  });

  test("lists the discovered Dante device with its channels and subscription", async ({ page }) => {
    await page.goto("/#map/devices");
    const drow = page.locator(`[data-testid="map-device-row"][data-name="${DEVICE}"]`);
    // Discovery plus the first ARC read: a few seconds on a real network.
    await expect(drow).toContainText("4 TX · 4 RX", { timeout: 30_000 });
    // A row per device the server lists; the page says nothing it need not (#345).
    const listed = ((await (await page.request.get("/api/devices")).json()).devices as unknown[]).length;
    await expect(page.getByTestId("map-device-row")).toHaveCount(listed);
    await expect(page.getByTestId("status")).toHaveText("");
    await expect(drow).toContainText("dcontroller-e2e test-box");
    await expect(drow).toContainText("48 kHz · 24 bit · latency 10.00 ms");

    // A click on the device shows its channels.
    await drow.click();
    await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
    const card = page.getByTestId("map-device-body");
    const rx = card.getByTestId("rx-channel");
    await expect(rx).toHaveCount(4);
    await expect(rx.nth(0)).toContainText("Stage L");
    await expect(rx.nth(0).getByTestId("rx-source")).toHaveText(`${DEVICE} 1 · Mix L`);
    await expect(rx.nth(0).getByTestId("rx-status")).not.toBeEmpty();
    await expect(rx.nth(1).getByTestId("rx-source")).toHaveText("");
    await expect(card.getByTestId("tx-channel")).toHaveText(["1 · Mix L", "2 · Mix R", "3 · Talkback", "4 · Click"]);

    // The page shows what the server read, not something of its own.
    const api = await page.evaluate(() => fetch("/api/devices").then((r) => r.json()));
    expect(api.enabled).toBe(true);
    const dev = api.devices.find((d: { name: string }) => d.name === DEVICE);
    expect(dev.channels.rx[0].source).toEqual({ channel: "Mix L", device: DEVICE });
    // dstack's own device answers the settings read with its config
    // (fixtures/device.toml): 48 kHz, no pull-up, 10 ms latency.
    expect(dev.settings).toMatchObject({
      sample_rate: 48000,
      pullup: 0,
      latency_configured_us: 10000,
      latency_active_us: 10000,
    });
    // Its product info (UDP 8700) and encoding (TX channels) come from the same config.
    expect(dev.info).toMatchObject({
      manufacturer: "dcontroller-e2e",
      model: "test-box",
      encoding_bits: 24,
    });
    const table = card.getByTestId("settings-table");
    await expect(table).toBeVisible();
    const row = (name: string) => table.locator("tr", { has: page.getByRole("rowheader", { name, exact: true }) }).locator("td");
    await expect(row("Sample rate")).toHaveText("48000 Hz");
    await expect(row("Encoding")).toHaveText("PCM 24 bit");
    await expect(row("Latency, active")).toHaveText("10.00 ms");
    await expect(row("Manufacturer")).toHaveText("dcontroller-e2e");
    await expect(row("Model")).toHaveText("test-box");
    // Each version the device reports is shown as the server read it.
    for (const [key, name] of [
      ["product_version", "Product version"],
      ["software_version", "Software"],
      ["firmware_version", "Firmware"],
      ["platform", "Dante platform"],
    ]) {
      if (dev.info[key]) await expect(row(name)).toHaveText(dev.info[key]);
      else await expect(row(name)).toHaveCount(0);
    }
    expect(console_msgs).toEqual([]);
  });

  test("a chosen device stays shown while the list refreshes", async ({ page }) => {
    await page.goto(`/#map/device/${DEVICE}`);
    const card = page.getByTestId("map-device-body");
    await expect(card.getByTestId("rx-table")).toBeVisible({ timeout: 30_000 });
    // Two poll intervals (3 s each) later the channels are still shown.
    await page.waitForTimeout(7_000);
    await expect(card.getByTestId("rx-table")).toBeVisible();
    await expect(page.getByTestId("map-title")).toHaveText(DEVICE);
    expect(console_msgs).toEqual([]);
  });
});
