import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { nav } from "../env";

// Dante patch scenes (#168) on the test device (ours to change). RX
// "Stage R" starts unsubscribed; the spec leaves it so.
const DEVICE = "dc-e2e-device";
const SCENE = "e2e with R";

async function stageR(page: Page) {
  const api = await page.evaluate(() => fetch("/api/devices").then((r) => r.json()));
  const dev = api.devices.find((d: { name: string }) => d.name === DEVICE);
  return dev.channels.rx.find((r: { label: string }) => r.label === "Stage R");
}

async function subscribe(page: Page, source: { channel: string; device: string } | null) {
  const r = await page.request.post("/api/subscription", { data: { rx_device: DEVICE, rx_channel: 2, source } });
  expect((await r.json()).ok).toBe(true);
}

async function confirm(page: Page, text: RegExp) {
  await expect(page.getByTestId("scene-confirm-text")).toHaveText(text);
  await page.getByTestId("scene-confirm-ok").click();
  await expect(page.getByTestId("scene-confirm")).toHaveCount(0, { timeout: 30_000 });
}

test.describe("scenes", () => {
  let console_msgs: string[];

  test.beforeEach(async ({ page }) => {
    console_msgs = [];
    page.on("console", (m: ConsoleMessage) => {
      if (m.type() === "error" || m.type() === "warning") console_msgs.push(`${m.type()}: ${m.text()}`);
    });
    page.on("pageerror", (e) => console_msgs.push(`pageerror: ${e.message}`));
  });

  test("save, preview, switch with read-back, and the way back", async ({ page }) => {
    test.setTimeout(120_000);
    await subscribe(page, { channel: "Mix R", device: DEVICE });
    try {
      await page.goto("/#map");
      await nav(page, "scenes");
      await expect(page.getByTestId("scenes-panel")).toBeVisible();
      const before = await page.evaluate(() => fetch("/api/scenes").then((r) => r.json()));

      // Save: choose the receiver, see its rows, confirm.
      await page.getByTestId("scene-name").fill(SCENE);
      await page.locator(`[data-testid="scene-device"][data-name="${DEVICE}"]`).click();
      await page.getByTestId("scene-draft").click();
      const draftR = page.locator(`[data-testid="draft-row"][data-rx="${DEVICE}/Stage R"]`);
      await expect(draftR).toContainText(`Mix R @ ${DEVICE}`);
      await expect(page.locator('[data-testid="draft-row"]')).toHaveCount(4);
      // One row is switched by someone else: kept in the scene, never sent.
      await page
        .locator(`[data-testid="draft-row"][data-rx="${DEVICE}/Spare 4"]`)
        .getByTestId("draft-elsewhere")
        .fill("switched by its app's config");
      await page.getByTestId("scene-save").click();
      // Cancel stores nothing.
      await page.getByTestId("scene-cancel").click();
      expect(await page.evaluate(() => fetch("/api/scenes").then((r) => r.json()))).toEqual(before);
      await page.getByTestId("scene-save").click();
      await confirm(page, new RegExp(`^Save scene “${SCENE}” with 4 rows of ${DEVICE}\\?$`));
      await expect(page.getByTestId("scene-line")).toHaveText(`Saved scene “${SCENE}”`);
      const row = page.locator(`[data-testid="scene-row"][data-name="${SCENE}"]`);
      await expect(row).toContainText("local");

      // A subscription changes by hand: the preview shows that one row.
      await subscribe(page, null);
      await row.getByTestId("scene-preview").click();
      await expect(page.getByTestId("scene-changes")).toHaveText("1 change(s)");
      const pr = page.locator(`[data-testid="preview-row"][data-rx="${DEVICE}/Stage R"]`);
      await expect(pr).toHaveAttribute("data-change", "true");
      await expect(pr).toContainText(`nothing`);
      await expect(pr).toContainText(`→ Mix R @ ${DEVICE}`);
      await expect(page.locator('[data-testid="preview-row"][data-change="false"]')).toHaveCount(3);
      const far = page.locator(`[data-testid="preview-row"][data-rx="${DEVICE}/Spare 4"]`);
      await expect(far).toHaveAttribute("data-elsewhere", "true");
      await expect(far).toContainText("managed elsewhere (switched by its app's config), not switched");
      await expect(page.getByTestId("scene-warning")).toHaveCount(0);
      await expect(page.getByTestId("scene-note")).toContainText("changes only the devices' live state");

      // Switch, confirmed: the row is read back connected, the rest kept.
      await page.getByTestId("scene-switch").click();
      await confirm(page, new RegExp(`^Switch to scene “${SCENE}”\\? 1 subscription\\(s\\) change`));
      const result = page.getByTestId("scene-result");
      await expect(page.getByTestId("scene-totals")).toHaveText(
        "4 rows: 1 changed, 2 kept, 0 failed, 1 managed elsewhere · read back: 3 as the scene, 0 not",
      );
      await expect(
        result.locator(`[data-testid="result-row"][data-rx="${DEVICE}/Spare 4"]`).getByTestId("result-action"),
      ).toHaveText("managed elsewhere (switched by its app's config)");
      const rr = result.locator(`[data-testid="result-row"][data-rx="${DEVICE}/Stage R"]`);
      await expect(rr).toHaveAttribute("data-ok", "true");
      await expect(rr.getByTestId("result-action")).toHaveText("changed");
      await expect(rr.getByTestId("result-state")).toContainText("connected");
      // The channel's level comes from the meters: a value, or "no signal".
      await expect(rr.getByTestId("result-level")).toHaveText(/dB|no signal|muted|CLIP/, { timeout: 20_000 });
      expect((await stageR(page)).source).toEqual({ channel: "Mix R", device: DEVICE });

      // The way back: its preview shows the change back, and switching restores it.
      const way = page.getByTestId("scene-way-back");
      await expect(way).toHaveText(new RegExp(`^Way back: before ${SCENE} `));
      const back = ((await way.textContent()) ?? "").replace(/^Way back: /, "");
      await way.click();
      await expect(page.getByTestId("scene-preview-panel")).toContainText(`Preview: ${back}`);
      await expect(pr).toContainText(`→ nothing`);
      await page.getByTestId("scene-switch").click();
      await confirm(page, /^Switch to scene “before /);
      await expect(page.getByTestId("scene-totals")).toContainText("1 changed");
      await expect(page.getByTestId("scene-totals")).toContainText("0 failed, 1 managed elsewhere");
      await expect.poll(async () => (await stageR(page)).source).toBeNull();

      // The changes log names the scene actions with the user.
      const log = await page.evaluate(() => fetch("/api/changes").then((r) => r.json()));
      const scenes = log.filter((e: { kind: string }) => e.kind === "scene");
      expect(scenes.some((e: { what: string; rx_label: string }) => e.what === "save" && e.rx_label === SCENE)).toBe(true);
      expect(scenes.some((e: { what: string; rx_label: string }) => e.what === "switch" && e.rx_label === SCENE)).toBe(true);

      // Delete both, confirmed.
      for (const name of [SCENE, back]) {
        await page.locator(`[data-testid="scene-row"][data-name="${name}"]`).getByTestId("scene-delete").click();
        await confirm(page, new RegExp(`^Delete scene “`));
        await expect(page.locator(`[data-testid="scene-row"][data-name="${name}"]`)).toHaveCount(0);
      }
      // The "before" scene of the way back stays until deleted.
      const left = await page.evaluate(() => fetch("/api/scenes").then((r) => r.json()));
      for (const s of left) {
        await page.request.post("/api/scenes/delete", { data: { name: s.name } });
      }
      expect(console_msgs).toEqual([]);
    } finally {
      await subscribe(page, null);
    }
  });
});
