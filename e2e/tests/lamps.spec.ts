import { test, expect, type ConsoleMessage, type Locator, type Page } from "@playwright/test";
import { NOSETTINGS, VIDEO, scrollTo } from "../env";

// A camera's tally light on the Map (#265, tally#1): a camera with a cambox
// in the node list (the stand-in `cam-e2e`) whose light is not on that
// cambox's USB warns on its own box, in its panel and in the strip's
// connections tile, while a tally service answers (the stand-in strih-tally,
// `global-setup.ts` `startNoSettings`, `POST /_test/lamp`); a light on WiFi
// below -70 dBm warns on its leg with its signal. Once the light is the
// cambox's, the warning goes.
const ID = NOSETTINGS.at;
const tally = (path: string, init?: RequestInit) => fetch(`http://${ID}${path}`, init);
const LAMP = "ESP-E2E0E1-9";
const BRIDGE = "CAM-E2E-usb";
const legHash = (id: string) => `#map/leg/${encodeURIComponent(ID)}/${encodeURIComponent(id)}`;
// The action, a hover where the pointer lands (#192): the box's own
// `<title>` and its panel's state.
const HOVER = "Plug the light into its cambox's USB; WiFi is for hand cameras";

// A real click at a box's middle (its SVG is replaced on every change:
// retry the read of its rect).
async function clickBox(page: Page, box: Locator) {
  await scrollTo(box);
  await expect(async () => {
    const r = await box.locator("rect").first().boundingBox();
    expect(r).not.toBeNull();
    await page.mouse.click(r!.x + r!.width / 2, r!.y + 14);
  }).toPass({ timeout: 10_000 });
}

test("a cambox camera's tally light not on its USB warns on its box, its leg and the strip", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await tally("/_test/reset", { method: "POST" });
  try {
    // The server's reads: the cambox in the node list, the tally service
    // answering with its three lights (none on cam-e2e).
    await expect
      .poll(async () => {
        const v = await (await page.request.get("/api/video")).json();
        return v.nodes.some((n: any) => n.name === VIDEO.cam && n.kind === "cambox" && !n.error);
      }, { timeout: 90_000, intervals: [2_000] })
      .toBe(true);
    const lamps = async () => {
      const s = ((await (await page.request.get("/api/services")).json()) as any[]).find((x) => x.id === ID);
      return (s?.status?.links ?? []).map((l: any) => `${l.to}:${l.driven_by}`).join(",");
    };
    await expect.poll(lamps, { timeout: 30_000, intervals: [1_000] }).toBe("cam5:wifi,cam2:cambox,cam8:null");

    // The rest of the rig quiet (#206's way: the real answer passed on):
    // no frames lost and every quality ok, no Dante or bridge figures
    // (earlier specs leave late packets and underruns in the window, which
    // the connections tile names first), so the camera's box and the strip
    // say only its light.
    await page.route("**/api/links", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      await route.fulfill({ response, json: { ...json, links: [], bridges: [] } });
    });
    await page.route("**/api/video", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      for (const c of json.connections) {
        for (const k of Object.keys(c)) if (/^(lost|duplicated|skipped)_/.test(k)) c[k] = 0;
        // Nor any taken too late or never arrived (#259).
        c.late = [0, 0, 0, 0];
        c.nothing = [0, 0, 0, 0];
        if (c.quality_health) {
          c.quality_health = "ok";
          c.quality_problems = [];
        }
      }
      for (const n of json.nodes) n.capture = null;
      await route.fulfill({ response, json });
    });

    await page.goto("/#map");
    const map = page.getByTestId("map");
    await page.getByTestId("map-layer-video").click();
    await expect(page.getByTestId("map-layer-video")).toHaveAttribute("aria-pressed", "true");
    const box = map.locator(`.node.video:not(.row):not(.machine)[data-node="${VIDEO.cam}"]`);
    const lampLine = box.getByTestId("map-node-lamp");
    const tile = page.getByTestId("tile-connections");

    // No light for it at all: its box warns, the action in its hover.
    await expect(lampLine).toHaveAttribute("data-lamp", "none", { timeout: 40_000 });
    await expect(lampLine).toHaveText("no tally light");
    await expect(box.locator(":scope > title")).toHaveText(`${VIDEO.cam} ${HOVER}`);
    await expect(box).toHaveClass(/\bwarn\b/);
    await expect(tile).toHaveClass(/\bwarn\b/, { timeout: 30_000 });
    await expect(tile.locator(".tile-sub")).toContainText(`no tally light: ${VIDEO.cam}`);
    // Its panel says the same, a click away, the action in the state's hover.
    await clickBox(page, box);
    await expect(page).toHaveURL(new RegExp(`#map/device/${VIDEO.cam}$`));
    await expect(page.getByTestId("map-state")).toHaveText("no tally light");
    await expect(page.getByTestId("map-state")).toHaveAttribute("title", HOVER);

    // Its light joins on WiFi, at -75 dBm: on WiFi, and weak on its leg.
    expect((await tally(`/_test/lamp?id=${LAMP}&to=${VIDEO.cam}&by=wifi&rssi=-75&letter=E`, { method: "POST" })).status).toBe(200);
    await expect(lampLine).toHaveAttribute("data-lamp", "wifi", { timeout: 30_000 });
    await expect(lampLine).toHaveText("tally light on WiFi");
    await expect(page.getByTestId("map-state")).toHaveText("tally light on WiFi");
    await expect(tile.locator(".tile-sub")).toContainText(`tally light on WiFi: ${VIDEO.cam}`);
    const leg = map.locator(`[data-testid="map-edge"][data-edge="${legHash(LAMP)}"]`);
    await expect(leg).toHaveAttribute("data-to", VIDEO.cam);
    await expect(leg).toHaveAttribute("data-state", "warn");
    const label = map.locator(`[data-testid="map-label"][data-edge="${legHash(LAMP)}"]`);
    await expect(label.locator("tspan.trouble.warn")).toHaveText("weak WiFi -75 dBm");
    // The leg's own panel: its words with the signal, its row warn too.
    await page.goto(`/${legHash(LAMP)}`);
    await expect(page.getByTestId("map-state")).toHaveText("weak WiFi -75 dBm");
    const row = page.locator(`[data-testid="svc-leg"][data-leg="${LAMP}"]`);
    await expect(row).toHaveAttribute("data-state", "warn");
    await expect(row).toContainText("weak WiFi -75 dBm");

    // Plugged into the cambox's USB: the light says so and the cambox's
    // bridge joins. The warning goes from the box, the panel and the strip;
    // the leg is no longer weak (WiFi is only its fallback now).
    expect((await tally("/_test/driver?letter=E&by=cambox", { method: "POST" })).status).toBe(200);
    expect((await tally(`/_test/lamp?id=${BRIDGE}&to=${VIDEO.cam}&by=cambox`, { method: "POST" })).status).toBe(200);
    await expect.poll(lamps, { timeout: 30_000, intervals: [1_000] }).toContain(`${VIDEO.cam}:cambox,${VIDEO.cam}:cambox`);
    await page.goto(`/#map/device/${VIDEO.cam}`);
    await expect(box).toBeVisible({ timeout: 30_000 });
    await expect(lampLine).toHaveCount(0, { timeout: 30_000 });
    await expect(box).not.toHaveClass(/\b(warn|bad)\b/);
    await expect(box.locator(":scope > title")).toHaveText(VIDEO.cam);
    await expect(page.getByTestId("map-state")).toHaveText("ok");
    await expect(page.getByTestId("map-state")).not.toHaveAttribute("title", /./);
    await expect(leg).toHaveAttribute("data-state", "ok");
    await expect(label).toHaveCount(0);
    await expect(tile.locator(".tile-sub")).not.toContainText("tally light");
  } finally {
    await page.unrouteAll({ behavior: "ignoreErrors" });
    await tally("/_test/reset", { method: "POST" });
  }
  expect(msgs).toEqual([]);
});

// #292, owner 18.12.2026: some cameras' lights run on WiFi (cam1, cam3,
// cam4 at the sites), a list in the box's config (`tally_wifi`, here
// `cam-e2e-hand`); for them a light on WiFi is no warning, no light at all
// still is. The real `/api/video` passed on with `cam-e2e` added to it.
test("a camera whose tally light may run on WiFi warns only with no light", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await tally("/_test/reset", { method: "POST" });
  try {
    await expect
      .poll(async () => {
        const v = await (await page.request.get("/api/video")).json();
        return v.nodes.some((n: any) => n.name === VIDEO.cam && n.kind === "cambox" && !n.error);
      }, { timeout: 90_000, intervals: [2_000] })
      .toBe(true);
    // The box's config, as the server gives it.
    expect((await (await page.request.get("/api/video")).json()).tally_wifi).toEqual([`${VIDEO.cam}-hand`]);
    await page.route("**/api/links", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      await route.fulfill({ response, json: { ...json, links: [], bridges: [] } });
    });
    await page.route("**/api/video", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      for (const c of json.connections) {
        for (const k of Object.keys(c)) if (/^(lost|duplicated|skipped)_/.test(k)) c[k] = 0;
        // Nor any taken too late or never arrived (#259).
        c.late = [0, 0, 0, 0];
        c.nothing = [0, 0, 0, 0];
        if (c.quality_health) {
          c.quality_health = "ok";
          c.quality_problems = [];
        }
      }
      for (const n of json.nodes) n.capture = null;
      json.tally_wifi = [...json.tally_wifi, VIDEO.cam];
      await route.fulfill({ response, json });
    });
    await page.goto("/#map");
    const map = page.getByTestId("map");
    await page.getByTestId("map-layer-video").click();
    const box = map.locator(`.node.video:not(.row):not(.machine)[data-node="${VIDEO.cam}"]`);
    const lampLine = box.getByTestId("map-node-lamp");
    const tile = page.getByTestId("tile-connections");
    // No light at all: it warns as any camera.
    await expect(lampLine).toHaveAttribute("data-lamp", "none", { timeout: 40_000 });
    // Its light joins on WiFi: its own way, no warning anywhere.
    expect((await tally(`/_test/lamp?id=${LAMP}&to=${VIDEO.cam}&by=wifi&rssi=-60&letter=E`, { method: "POST" })).status).toBe(200);
    await expect(lampLine).toHaveCount(0, { timeout: 30_000 });
    await expect(box).not.toHaveClass(/\b(warn|bad)\b/);
    await expect(tile.locator(".tile-sub")).not.toContainText("tally light");
    const leg = map.locator(`[data-testid="map-edge"][data-edge="${legHash(LAMP)}"]`);
    await expect(leg).toHaveAttribute("data-state", "ok");
  } finally {
    await page.unrouteAll({ behavior: "ignoreErrors" });
    await tally("/_test/reset", { method: "POST" });
  }
  expect(msgs).toEqual([]);
});
