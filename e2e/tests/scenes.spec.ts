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
      await expect(draftR).toContainText(`${DEVICE} 2 · Mix R`);
      await expect(page.locator('[data-testid="draft-row"]')).toHaveCount(4);
      // A state that moves between the rows shown and the confirm is not saved.
      await subscribe(page, null);
      await page.getByTestId("scene-save").click();
      await confirm(page, /^Save scene /);
      await expect(page.getByTestId("scene-line")).toHaveText(/^Not saved: the receivers report another state/);
      expect(await page.evaluate(() => fetch("/api/scenes").then((r) => r.json()))).toEqual(before);
      await subscribe(page, { channel: "Mix R", device: DEVICE });
      await page.getByTestId("scene-draft").click();
      await expect(draftR).toContainText(`${DEVICE} 2 · Mix R`);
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
      await expect(pr).toContainText(`→ ${DEVICE} 2 · Mix R`);
      await expect(page.locator('[data-testid="preview-row"][data-change="false"]')).toHaveCount(3);
      await expect(page.getByTestId("scene-warning")).toHaveCount(0);
      await expect(page.getByTestId("scene-note")).toContainText("changes only the devices' live state");

      // A receiver that moves between the preview and the confirm: the switch is refused,
      // nothing is sent or saved, and the preview shows the state now.
      const scenesBefore = (await page.request.get("/api/scenes").then((r) => r.json())).length;
      await subscribe(page, { channel: "Mix R", device: DEVICE });
      await page.getByTestId("scene-switch").click();
      await confirm(page, /^Switch to scene /);
      await expect(page.getByTestId("scene-line")).toHaveText(/^Not switched: the receivers changed since the preview/);
      await expect(page.getByTestId("scene-changes")).toHaveText("0 change(s)");
      expect((await page.request.get("/api/scenes").then((r) => r.json())).length).toBe(scenesBefore);
      expect((await stageR(page)).source).toEqual({ channel: "Mix R", device: DEVICE });
      await subscribe(page, null);
      await row.getByTestId("scene-preview").click();
      await expect(page.getByTestId("scene-changes")).toHaveText("1 change(s)");

      // Switch, confirmed: the row is read back connected, the rest kept.
      await page.getByTestId("scene-switch").click();
      await confirm(page, new RegExp(`^Switch to scene “${SCENE}”\\? 1 subscription\\(s\\) change`));
      const result = page.getByTestId("scene-result");
      await expect(page.getByTestId("scene-totals")).toHaveText(
        "4 rows: 1 changed, 3 kept, 0 failed · read back: 4 as the scene, 0 not",
      );
      const rr = result.locator(`[data-testid="result-row"][data-rx="${DEVICE}/Stage R"]`);
      await expect(rr).toHaveAttribute("data-ok", "true");
      await expect(rr.getByTestId("result-action")).toHaveText("changed");
      await expect(rr.getByTestId("result-state")).toContainText("connected");
      // The channel's level comes from the meters: a level, or "no signal" when silent.
      await expect(rr.getByTestId("result-level").locator('[data-testid="level-on"], [data-testid="level-silent"]')).toBeVisible({
        timeout: 20_000,
      });
      expect((await stageR(page)).source).toEqual({ channel: "Mix R", device: DEVICE });

      // The last switch is shown, every row as the scene.
      await expect(page.getByTestId("last-panel")).toContainText(`Last switch: ${SCENE}`);
      await expect(page.getByTestId("last-state")).toHaveText("every row is as the scene");
      // A subscription changes outside the scene (as an app restart would bring an old one back):
      // the check shows that row, and nothing is switched by itself.
      await subscribe(page, { channel: "Talkback", device: DEVICE });
      await page.getByTestId("last-check").click();
      await expect(page.getByTestId("last-state")).toHaveText("1 row(s) differ from the scene now");
      const lr = page.locator(`[data-testid="last-row"][data-rx="${DEVICE}/Stage R"]`);
      await expect(lr).toContainText(`${DEVICE} 3 · Talkback`);
      await expect(lr).toContainText(`${DEVICE} 2 · Mix R`);
      // Nothing switches it back by itself.
      await page.waitForTimeout(3_000);
      expect((await stageR(page)).source).toEqual({ channel: "Talkback", device: DEVICE });
      // Switch again: the same confirmation and read-back.
      await page.getByTestId("last-switch-again").click();
      await confirm(page, new RegExp(`^Switch to scene “${SCENE}”\\? 1 subscription\\(s\\) change`));
      await expect(page.getByTestId("scene-totals")).toHaveText(
        "4 rows: 1 changed, 3 kept, 0 failed · read back: 4 as the scene, 0 not",
      );
      await expect(rr.getByTestId("result-state")).toContainText("connected");
      await expect(page.getByTestId("last-state")).toHaveText("every row is as the scene");
      expect((await stageR(page)).source).toEqual({ channel: "Mix R", device: DEVICE });

      // The way back of that switch: its preview shows the change back (to the state
      // before it), and switching restores it.
      const way = page.getByTestId("scene-way-back");
      await expect(way).toHaveText(new RegExp(`^Way back: before ${SCENE} `));
      const back = ((await way.textContent()) ?? "").replace(/^Way back: /, "");
      await way.click();
      await expect(page.getByTestId("scene-preview-panel")).toContainText(`Preview: ${back}`);
      await expect(pr).toContainText(`→ ${DEVICE} 3 · Talkback`);
      await page.getByTestId("scene-switch").click();
      await confirm(page, /^Switch to scene “before /);
      await expect(page.getByTestId("scene-totals")).toContainText("1 changed");
      await expect(page.getByTestId("scene-totals")).toContainText("0 failed");
      await expect.poll(async () => (await stageR(page)).source).toEqual({ channel: "Talkback", device: DEVICE });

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
      expect(console_msgs).toEqual([]);
    } finally {
      // Leave no scene behind (the way back of the way back too), and Stage R unsubscribed.
      const left = await page.request.get("/api/scenes").then((r) => r.json());
      for (const s of left) {
        await page.request.post("/api/scenes/delete", { data: { name: s.name } });
      }
      await subscribe(page, null);
    }
  });
});
