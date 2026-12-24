import { test, expect, type ConsoleMessage } from "@playwright/test";
import { PIN } from "../env";

// dcontroller #277: each Dante device's dstack version (its ARC record's
// `dstack_vers`) against the version the rig's pin file names for its
// model, never against dstack's latest release (owner, 17.12.2026: every
// correctly pinned device stood amber). The server reads a real pin file
// (`PIN`, its `[[dstack_pins]]` entry): the test device is on its pin. A
// device off it is the server's real answer passed on with the test
// device's `dstack` set older (e2e.md: a figure the quiet namespace never
// produces). The other stand-ins' models have no pin.
const DEVICE = "dc-e2e-device";

test("a device on its rig pin has no alarm; one off it says both versions, in its panel, and is no trouble of the Map", async ({ page }) => {
  // The server may start before the pin file is served: read again after 60 s.
  test.setTimeout(180_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  await expect
    .poll(async () => {
      const d = ((await (await page.request.get("/api/devices")).json()).devices as any[]).find((x) => x.name === DEVICE);
      return [d?.dstack, d?.dstack_pin];
    }, { timeout: 100_000 })
    .toEqual([PIN.version, PIN.version]);
  // No device of another model is judged.
  const all = (await (await page.request.get("/api/devices")).json()).devices as any[];
  expect(all.filter((d) => d.dstack_pin && d.model !== PIN.model)).toEqual([]);

  // On its pin: the version in its panel, no alarm anywhere.
  await page.goto(`/#map/device/${DEVICE}`);
  await expect(page.getByTestId("map-what")).toContainText(`dstack ${PIN.version}`, { timeout: 30_000 });
  await expect(page.getByTestId("map-state")).not.toContainText("pinned");
  await expect(page.getByTestId("map-tiles-top")).not.toContainText("pinned dstack");

  // Off its pin.
  await page.route("**/api/devices", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    json.devices.find((d: { name: string }) => d.name === DEVICE).dstack = "0.6.1";
    await route.fulfill({ response, json });
  });
  await page.reload();
  const words = `dstack 0.6.1, pinned ${PIN.version}`;
  await expect(page.getByTestId("map-what")).toContainText(words, { timeout: 30_000 });
  await expect(page.getByTestId("map-state")).not.toContainText("pinned");
  // A version is nothing wrong with the sound (#345): the strip and the
  // device's box do not say it.
  await expect(page.getByTestId("map-tiles-top").getByTestId("tile-clock")).toBeVisible();
  await expect(page.getByTestId("map-tiles-top")).not.toContainText("dstack");
  await expect(page.getByTestId("map").locator(`[data-testid="map-node"][data-node="${DEVICE}"] text`).first()).toBeVisible();
  await expect(page.getByTestId("map").locator(`[data-testid="map-node"][data-node="${DEVICE}"] .sub.warn`, { hasText: "dstack" })).toHaveCount(0);
  await page.unroute("**/api/devices");
  expect(msgs).toEqual([]);
});
