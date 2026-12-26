import { test, expect, type ConsoleMessage } from "@playwright/test";
import { VIDEO } from "../env";

const enc = (x: string) => encodeURIComponent(x).replace(/[!'()*]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase());

// dcontroller #289 (vstack#98): vcapture (the camera's capture program,
// vstack 1.9.8) says its JPEG XS link as a contract v2 leg. The leg and the
// strih's receive record of the same camera -> strih link are ONE line on
// the Map: the receiver's, with the sender's detail in its hover. The
// namespace has no vcapture: the server's real `/api/services` answer is
// passed on with one added (e2e.md: a figure the quiet namespace never
// produces). The merge itself is unit-tested (`services::tests`).
test("a camera's JPEG XS leg from vcapture is the strih's line, never a second one", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const detail = "4 bpp (cap 4) · 30.0 fps · lost 0/5 s";
  const id = "127.0.0.9:8896";
  await page.route("**/api/services", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    json.push({
      id,
      host: "127.0.0.9",
      app: "vcapture",
      version: "1.9.8",
      health: "ok",
      problems: [],
      age_s: 1,
      contract: 2,
      state: "on",
      switchable: false,
      machine: { name: VIDEO.cam, addresses: ["127.0.0.9"] },
      status: {
        app: "vcapture",
        health: "ok",
        links: [{ id: "jxs", to: VIDEO.obs, kind: "jpeg-xs", direction: "up", health: "ok", problems: [], detail }],
      },
    });
    await route.fulfill({ response, json });
  });
  await page.goto("/#map");
  await page.getByTestId("map-layer-video").click();
  const line = page.locator(`[data-testid="map-edge"][data-edge="#map/video/${enc(VIDEO.conn)}"]`);
  await expect(line.locator("path.hit > title")).toContainText(`sender: ${detail}`, { timeout: 40_000 });
  // No leg of its own: one line between the two boxes.
  await expect(page.locator(`[data-testid="map-edge"][data-edge^="#map/leg/${enc(id)}"]`)).toHaveCount(0);
  // A leg that is fine is no line under its row (#345): the row's hover says
  // it (review 2 of PR #291).
  const row = page.getByTestId("map").locator(`.node.row[data-node="${id}"]`);
  await expect(row.locator("title").first()).toContainText("jxs: 1 link ok");
  await expect(row.getByTestId("map-row-why").filter({ hasText: "jxs" })).toHaveCount(0);
  // The camera's row in its PC says the quality it sends, and so does its
  // panel (#381).
  const cam = page.getByTestId("map").locator(`.node.row[data-node="${VIDEO.cam}"]`);
  await expect(cam.getByTestId("map-row-words")).toHaveText("4 bpp");
  await cam.locator("text.name").first().click();
  await expect(page).toHaveURL(new RegExp(`#map/device/${VIDEO.cam}$`));
  await expect(page.getByTestId("map-fig-jxs")).toContainText("4 bpp");
  // The service's panel: its leg's row opens that line, never a leg.
  await page.goto(`/#map/service/${enc(id)}`);
  await expect(page.getByTestId("map-title")).toContainText(id, { timeout: 30_000 });
  await expect(page.locator('[data-testid="svc-leg"][data-leg="jxs"] [data-testid="svc-leg-open"]')).toHaveAttribute(
    "href",
    `#map/video/${enc(VIDEO.conn)}`,
  );
  await page.unroute("**/api/services");
  expect(msgs).toEqual([]);
});
