import { test, expect, type ConsoleMessage } from "@playwright/test";

// dcontroller #277 (dstack#616): each Dante device's dstack version (its
// ARC record's `dstack_vers`) against the latest dstack release. The
// namespace has no way out to GitHub, so the server judges by the dstack it
// is built with (`dstack_latest.from` "pin"), which is the test device's
// own: nothing is behind. A device behind is the server's real answer
// passed on with the test device's `dstack` set older (e2e.md: a figure
// the quiet namespace never produces). The latest's read, the pin and the
// comparison are unit-tested (`dstackver::tests`, server and web).
const DEVICE = "dc-e2e-device";

test("a device behind the latest dstack is amber, says both versions in its panel and on the Network tile; one on the latest says its version only", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  // The real answer: the test device's version, judged by the pin.
  let version = "";
  await expect
    .poll(async () => {
      const all = await (await page.request.get("/api/devices")).json();
      const d = (all.devices as any[]).find((x) => x.name === DEVICE);
      version = d?.dstack ?? "";
      return [version !== "", all.dstack_latest?.from];
    }, { timeout: 60_000 })
    .toEqual([true, "pin"]);
  const latest = (await (await page.request.get("/api/devices")).json()).dstack_latest.version;
  expect(version).toBe(latest);
  await page.goto(`/#map/device/${DEVICE}`);
  await expect(page.getByTestId("map-what")).toContainText(`dstack ${version}`, { timeout: 30_000 });
  await expect(page.getByTestId("map-state")).not.toContainText("latest");

  // Behind: amber on its box, both versions in its panel, the tile.
  await page.route("**/api/devices", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    json.devices.find((d: { name: string }) => d.name === DEVICE).dstack = "0.6.1";
    await route.fulfill({ response, json });
  });
  await page.reload();
  const words = `dstack 0.6.1, latest ${latest}`;
  await expect(page.getByTestId("map-state")).toContainText(words, { timeout: 30_000 });
  await expect(page.getByTestId("map-what")).toContainText(words);
  const box = page.locator(`g.node[data-node="${DEVICE}"]:not(.row):not(.machine)`);
  await expect(box).toHaveClass(/\b(warn|bad)\b/);
  // The Network tile: amber unless something red stands on it (a full
  // run's earlier specs); its sub names the device.
  const tile = page.getByTestId("map-tiles-top").getByTestId("tile-network");
  await expect(tile).toBeVisible();
  await expect(tile).toHaveClass(/\b(warn|bad)\b/);
  await expect(tile.locator(".tile-sub")).toContainText(`1 device behind dstack ${latest}: ${DEVICE}`);
  await page.unroute("**/api/devices");
  expect(msgs).toEqual([]);
});
