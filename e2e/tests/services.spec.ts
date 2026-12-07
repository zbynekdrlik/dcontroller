import { test, expect, type ConsoleMessage } from "@playwright/test";
import { SERVICE, nav } from "../env";

// A rig service on the Map (#197): its box under its host's, coloured by
// its own health; its panel shows the status and a settings form drawn
// from its schema; a save is confirmed, read back and logged; a refused
// save (400 a field, 412 stale) shows the service's own words. The service
// is the suite's test double (`global-setup.ts` `startService`).
const ID = SERVICE.at;
const svc = (path: string, init?: RequestInit) => fetch(`http://${SERVICE.at}${path}`, init);

test("a rig service is seen, set up and logged from the Map", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await svc("/_test/reset", { method: "POST" });
  try {
    // The reader's first ask can come before the double listens: wait for
    // its answer.
    const state = async () =>
      ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === ID)?.health ?? null;
    await expect.poll(state, { timeout: 30_000, intervals: [1_000] }).toBe("warn");

    await page.goto("/#map");
    const node = page.locator(`svg.map g.node.service[data-service="${ID}"]`);
    // Coloured by its own health, named by the app it says it is.
    await expect(node).toHaveClass(/\bwarn\b/, { timeout: 30_000 });
    await expect(node).toContainText("e2e-display 1.2.3");
    await expect(node).toContainText("NDI source not found: CAM 1");
    // Under the box of its host (the test device on the same address).
    const host = page.locator(`svg.map g.node[data-node="${SERVICE.device}"]`);
    const at = async () => {
      const [a, b] = [await host.locator("rect").boundingBox(), await node.locator("rect").boundingBox()];
      return a && b ? Math.abs(a.x - b.x) < 1 && b.y > a.y : null;
    };
    await expect.poll(at, { timeout: 10_000 }).toBe(true);

    await node.click();
    await expect(page).toHaveURL(/#map\/service\//);
    await expect(node).toHaveClass(/\bsel\b/);
    const panel = page.getByTestId("svc-panel");
    await expect(panel.getByTestId("svc-health")).toHaveText("warn");
    await expect(panel.getByTestId("svc-app")).toHaveText("e2e-display 1.2.3");
    await expect(panel.getByTestId("svc-problems")).toContainText("NDI source not found: CAM 1");
    await expect(panel.getByTestId("svc-status")).toContainText("ndi_connected");

    // The form from the schema: a picker from the sources, a number, a box.
    const field = (path: string) => panel.locator(`[data-testid="svc-input"][data-path="${path}"]`);
    await expect(field("ndi.source")).toHaveValue("CAM 1", { timeout: 15_000 });
    await expect(field("ndi.source").locator("option")).toHaveText(["none", "CAM 1", "CAM 2"]);
    await expect(field("output.mode")).toHaveValue("1920x1080@50");
    await expect(field("volume_db")).toHaveValue("-6");
    await expect(field("mute")).not.toBeChecked();

    // A value past its schema's range is refused in the form, naming it.
    await field("volume_db").fill("20");
    await field("volume_db").blur();
    await expect(panel.getByTestId("svc-field-error")).toHaveText("Volume: at most 12");
    await panel.getByTestId("svc-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText("Volume: at most 12");
    await expect(page.getByTestId("svc-confirm")).toHaveCount(0);
    await field("volume_db").fill("-6");
    await field("volume_db").blur();
    await expect(panel.getByTestId("svc-field-error")).toHaveCount(0);

    // A value only the service refuses: its 400 in its own words, nothing saved.
    await field("output.mode").selectOption("1280x720@50");
    await panel.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText(["Output › Mode: 1920x1080@50 → 1280x720@50"]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText(
      "refused by the service: HTTP 400: output.mode 1280x720@50 is not offered by this display",
    );
    expect((await (await svc("/api/config")).json()).output.mode).toBe("1920x1080@50");
    await field("output.mode").selectOption("1920x1080@50");

    // Two fields changed, confirmed in a dialog that lists them.
    await field("volume_db").fill("-3");
    await field("volume_db").blur();
    await field("ndi.source").selectOption("CAM 2");
    await panel.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText(["NDI › Source: CAM 1 → CAM 2", "Volume: -6 → -3"]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText("saved and read back: 2 fields changed");
    await expect(page.getByTestId("svc-confirm")).toHaveCount(0);
    // Read back into the form, and really in the service.
    await expect(field("ndi.source")).toHaveValue("CAM 2");
    await expect(field("volume_db")).toHaveValue("-3");
    const now = await (await svc("/api/config")).json();
    expect([now.ndi.source, now.volume_db]).toEqual(["CAM 2", -3]);
    // Its source found, the service says ok: the box turns green.
    await expect(node).toHaveClass(/\bok\b/, { timeout: 30_000 });
    await expect(panel.getByTestId("svc-health")).toHaveText("ok");

    // Another client saved meanwhile: the stale save is refused (412).
    await svc("/_test/touch", { method: "POST" });
    await field("mute").check();
    await panel.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText(["Mute: false → true"]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText(
      "refused by the service: HTTP 412: config changed since it was read; read it again",
    );
    expect((await (await svc("/api/config")).json()).mute).toBe(false);
    // Read again: the edit is dropped, what the service holds shows.
    await panel.getByTestId("svc-reload").click();
    await expect(field("mute")).not.toBeChecked();
    await expect(field("ndi.source")).toHaveValue("CAM 2");

    // Every save is logged: who, the fields before, asked and after.
    await nav(page, "changes");
    const rows = page.locator('[data-testid="change-row"][data-kind="service"]');
    const saved = rows.filter({ hasText: "saved and read back" });
    await expect(saved).toHaveCount(1);
    await expect(saved).toContainText(`e2e-display settings @ ${ID}`);
    await expect(saved.locator("td").nth(3)).toHaveText("ndi.source: CAM 1 · volume_db: -6");
    await expect(saved.locator("td").nth(4)).toHaveText("ndi.source: CAM 2 · volume_db: -3");
    await expect(saved.locator("td").nth(5)).toHaveText("ndi.source: CAM 2 · volume_db: -3");
    await expect(rows.filter({ hasText: "HTTP 412" })).toHaveCount(1);
    await expect(rows.filter({ hasText: "HTTP 400" })).toHaveCount(1);
  } finally {
    await svc("/_test/reset", { method: "POST" });
  }
  expect(msgs).toEqual([]);
});
