import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { SERVICE, nav } from "../env";

// A scene also holds rig services' settings (#252): the stand-in service
// (`startService` in global-setup.ts) beside the test device's Stage R.
const DEVICE = "dc-e2e-device";
const SCENE = "e2e services";
const ID = SERVICE.at;

const svc = async (path: string, init?: RequestInit) => {
  const r = await fetch(`http://${ID}${path}`, init);
  expect(r.ok).toBe(true);
  return r;
};
const config = async () => (await svc("/api/config")).json();

/** Another client of the service (its own page) sets these values. */
async function byHand(change: (c: any) => void) {
  const r = await svc("/api/config");
  const c = await r.json();
  change(c);
  await svc("/api/config", { method: "PUT", headers: { "if-match": r.headers.get("etag")! }, body: JSON.stringify(c) });
}

async function subscribe(page: Page, channel: string | null) {
  const source = channel && { channel, device: DEVICE };
  const r = await page.request.post("/api/subscription", { data: { rx_device: DEVICE, rx_channel: 2, source } });
  expect((await r.json()).ok).toBe(true);
}

async function confirm(page: Page, text: RegExp) {
  await expect(page.getByTestId("scene-confirm-text")).toHaveText(text);
  await page.getByTestId("scene-confirm-ok").click();
  await expect(page.getByTestId("scene-confirm")).toHaveCount(0, { timeout: 40_000 });
}

test("a scene holds a rig service's settings: saved, switched, refused, and set once it answers again", async ({ page }) => {
  test.setTimeout(240_000);
  const said: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") said.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => said.push(`pageerror: ${e.message}`));
  const changes = async () => (await page.request.get("/api/changes")).json();
  const listed = async () =>
    (await (await page.request.get("/api/devices")).json()).devices.find((d: { name: string }) => d.name === DEVICE)?.channels?.rx?.length ?? 0;
  await svc("/_test/reset", { method: "POST" });
  await expect.poll(listed, { timeout: 60_000 }).toBeGreaterThan(1);
  await subscribe(page, "Mix R");
  try {
    await page.goto("/#map");
    await nav(page, "scenes");

    // Save: the service ticked beside the receiver; its values shown first.
    // One that serves no settings (the no-settings stand-in) is not offered.
    const tick = page.locator(`[data-testid="scene-service"][data-id="${ID}"]`);
    await expect(tick).toContainText("e2e-display");
    const served = await (await page.request.get("/api/services")).json();
    expect(await page.getByTestId("scene-service").count()).toBeLessThan(served.length);
    await page.getByTestId("scene-name").fill(SCENE);
    await page.locator(`[data-testid="scene-device"][data-name="${DEVICE}"]`).click();
    await tick.click();
    await page.getByTestId("scene-draft").click();
    const shown = page.locator('[data-testid="draft-setting"][data-key="volume_db"]');
    await expect(shown).toContainText("Volume");
    const first = await config();
    await expect(shown.locator("td").last()).toHaveText(String(first.volume_db));
    await page.getByTestId("scene-save").click();
    await confirm(page, new RegExp(`^Save scene “${SCENE}” with 4 rows of ${DEVICE} and the settings of e2e-display · `));
    await expect(page.getByTestId("scene-line")).toHaveText(`Saved scene “${SCENE}”`);
    const row = page.locator(`[data-testid="scene-row"][data-name="${SCENE}"]`);
    await expect(row.getByTestId("scene-row-services")).toHaveText(`e2e-display ${ID}`);

    // Changed elsewhere: the preview names the field, now and in the scene.
    const other = first.volume_db - 6;
    await byHand((c) => (c.volume_db = other));
    await row.getByTestId("scene-preview").click();
    const set = page.locator('[data-testid="scene-preview-panel"] [data-testid="setting-row"]');
    await expect(set).toHaveCount(1);
    await expect(set.locator("td")).toHaveText([/^e2e-display · /, "Volume", String(other), `→ ${first.volume_db}`]);
    await expect(page.getByTestId("scene-changes")).toHaveText("1 change(s)");

    // It moves again before the confirm: refused, nothing sent, the preview reads anew.
    await byHand((c) => (c.volume_db = other - 1));
    await page.getByTestId("scene-switch").click();
    await confirm(page, /0 subscription\(s\) and 1 setting\(s\) change/);
    await expect(page.getByTestId("scene-line")).toHaveText(/^Not switched: the services' settings changed since the preview/);
    expect((await config()).volume_db).toBe(other - 1);
    await expect(set.locator("td").nth(2)).toHaveText(String(other - 1));

    // Switched: written, read back, logged; everything is as the scene.
    await page.getByTestId("scene-switch").click();
    await confirm(page, /^Switch to scene /);
    const result = page.locator(`[data-testid="setting-result"][data-id="${ID}"]`);
    await expect(result).toHaveAttribute("data-ok", "true");
    await expect(result.getByTestId("setting-action")).toHaveText("changed");
    await expect(page.getByTestId("scene-totals")).toHaveClass(/ok/);
    expect(await config()).toEqual(first);
    await expect(page.getByTestId("last-state")).toHaveText("every row is as the scene");
    const saved = (await changes()).find((e: { kind: string; rx_device: string }) => e.kind === "service" && e.rx_device === ID);
    expect(saved).toMatchObject({ ok: true, user: "local", name_asked: `volume_db: ${first.volume_db}` });

    // The way back holds the settings the switch changed.
    await page.getByTestId("scene-way-back").click();
    await expect(page.getByTestId("scene-preview-panel")).toContainText("Preview: before ");
    await expect(set.locator("td").nth(3)).toHaveText(`→ ${other - 1}`);
    await page.getByTestId("scene-preview-close").click();

    // Refused by the service: in its words, and the Dante row is set all the same.
    await byHand((c) => (c.volume_db = other));
    await subscribe(page, null);
    await svc("/_test/refuse?error=OBS%20is%20streaming", { method: "POST" });
    await row.getByTestId("scene-preview").click();
    await expect(page.getByTestId("scene-changes")).toHaveText("2 change(s)");
    await page.getByTestId("scene-switch").click();
    await confirm(page, /1 subscription\(s\) and 1 setting\(s\) change/);
    await expect(result).toHaveAttribute("data-ok", "false");
    await expect(result).toContainText("refused by the service: HTTP 409: OBS is streaming");
    await expect(page.getByTestId("scene-totals")).toContainText("1 changed, 3 kept, 0 failed");
    await expect(page.getByTestId("scene-totals")).toContainText("services: 0 changed, 0 kept, 1 failed");
    await expect(page.locator(`[data-testid="result-row"][data-rx="${DEVICE}/Stage R"]`)).toHaveAttribute("data-ok", "true");
    expect((await config()).volume_db).toBe(other);
    await expect(page.getByTestId("last-state")).toHaveText("1 setting(s) differ from the scene now");

    // Off at the switch: named, waited for, and set once it answers again.
    await svc("/_test/reset", { method: "POST" });
    await byHand((c) => (c.volume_db = other));
    await svc("/_test/silent?on=1", { method: "POST" });
    await expect
      .poll(async () => (await (await page.request.get("/api/services")).json()).find((s: { id: string }) => s.id === ID).error, { timeout: 30_000 })
      .toBeTruthy();
    await row.getByTestId("scene-preview").click();
    await expect(page.locator('[data-testid="scene-preview-panel"] [data-testid="setting-trouble"]')).toContainText("no answer");
    await page.getByTestId("scene-switch").click();
    await confirm(page, /^Switch to scene /);
    await expect(result.getByTestId("setting-action")).toHaveText("waiting");
    await expect(page.getByTestId("last-state")).toHaveText("waiting for 1 service(s)");
    await expect(page.getByTestId("last-services-waiting")).toContainText("Set when on: e2e-display");
    await svc("/_test/silent?on=0", { method: "POST" });
    await expect.poll(async () => (await config()).volume_db, { timeout: 40_000 }).toBe(first.volume_db);
    await expect
      .poll(async () => (await changes()).find((e: { kind: string; what: string }) => e.kind === "scene" && e.what === "arrival") ?? null, { timeout: 15_000 })
      .toMatchObject({ ok: true, rx_label: SCENE, user: `scene ${SCENE} (local)` });
    await page.getByTestId("last-check").click();
    await expect(page.getByTestId("last-state")).toHaveText("every row is as the scene");
    await expect(page.locator(`[data-testid="last-service-arrival"][data-id="${ID}"]`)).toContainText("answers again: changed");

    // It stays on: a change by hand holds.
    await byHand((c) => (c.volume_db = other));
    await page.waitForTimeout(12_000);
    expect((await config()).volume_db).toBe(other);
    expect(said).toEqual([]);
  } finally {
    await svc("/_test/reset", { method: "POST" });
    for (const s of await (await page.request.get("/api/scenes")).json()) {
      await page.request.post("/api/scenes/delete", { data: { name: s.name } });
    }
    await subscribe(page, null);
  }
});
