import { test, expect, type ConsoleMessage } from "@playwright/test";

// dcontroller #272 (dstack v0.6.298, dstack#609): a device's ARC record says
// `dstack_leg_filter=open` while its PC's Dante-leg filter does not work,
// `unknown` while the check could not be made. The namespace's devices run
// on loopback, which has no leg, so none says it: the server's real
// `/api/devices` answer is passed on with the test device's `leg_filter` set
// (e2e.md: a figure the quiet namespace never produces). The server's own
// read of the key is unit-tested (`dante::tests`).
const DEVICE = "dc-e2e-device";

test("a PC's Dante firewall off: its box red, the Network tile, the panel; unchecked only in the panel", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  // The server's real answer carries the field: nothing to say on loopback.
  await expect
    .poll(async () => {
      const d = ((await (await page.request.get("/api/devices")).json()).devices as any[]).find((x) => x.name === DEVICE);
      return d ? ("leg_filter" in d ? d.leg_filter : "missing") : "not listed";
    }, { timeout: 60_000 })
    .toBeNull();

  let word = "open";
  await page.route("**/api/devices", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    json.devices.find((d: { name: string }) => d.name === DEVICE).leg_filter = word;
    await route.fulfill({ response, json });
  });
  await page.goto("/#map");
  const box = page.locator(`g.node[data-node="${DEVICE}"]:not(.row):not(.machine)`);
  await expect(box.getByTestId("map-node-leg")).toHaveText("Dante firewall off", { timeout: 30_000 });
  await expect(box).toHaveClass(/\bbad\b/);
  await expect(box.locator(":scope > title")).toContainText("firewall does not keep other programs' traffic off the Dante network");

  // The strip's Network tile shows (bad) and opens the device.
  const tile = page.getByTestId("map-tiles-top").getByTestId("tile-network");
  await expect(tile).toBeVisible();
  await expect(tile).toHaveClass(/\bbad\b/);
  // The headline, not the hover-only sub (live SNV 16.12.2026: a red
  // "18 links" said nothing).
  await expect(tile.locator(".tile-value")).toHaveText("1 Dante firewall off");
  await expect(tile.locator(".tile-sub")).toContainText(DEVICE);
  await expect(tile).toHaveAttribute("href", `#map/device/${DEVICE}`);
  // The strip shows a tile only while it is in trouble: one appearing
  // before this tile in a full run moves it between a pointer's aim and
  // its press (CI run 49724512141 landed on Clock), so the click goes to
  // the element itself.
  await tile.dispatchEvent("click");
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  await expect(page.getByTestId("map-state")).toContainText("Dante firewall off");
  await expect(page.getByTestId("map-what")).toContainText("Dante firewall off");

  // Not known: no alarm on the box or in the strip, said in the panel.
  word = "unknown";
  await page.reload();
  await expect(page.getByTestId("map-what")).toContainText("Dante firewall unchecked", { timeout: 30_000 });
  await expect(box.getByTestId("map-node-leg")).toHaveCount(0);
  // The box may be in trouble for its own reasons (the namespace's dsync
  // stand-in): only the leg's words are checked, never its colour alone.
  await expect(page.getByTestId("map-state")).not.toContainText("Dante firewall");
  await expect(box.locator(":scope > title")).not.toContainText("Dante-leg filter");
  // The Network tile may show for another device's link (a full run's
  // earlier specs): only the leg's words are checked.
  await expect(page.getByTestId("map-what")).toBeVisible();
  await expect(page.getByTestId("map-tiles-top")).not.toContainText("Dante firewall");
  await page.unroute("**/api/devices");
  expect(msgs).toEqual([]);
});
