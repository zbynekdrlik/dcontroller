import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { nav, newEntries, root, routed, run } from "../env";

// Dante patch scenes (#168) on the test device (ours to change). RX
// "Stage R" starts unsubscribed; the spec leaves it so.
const DEVICE = "dc-e2e-device";
const SCENE = "e2e with R";
// Dante Controller's rename of a device over its ARC (#217, #251).
const ARC = resolve(root, "target/debug/examples/arc_rename");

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
      await expect(page.getByTestId("scene-line")).toHaveText(/^Not switched: the receivers or the scene changed since the preview/);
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
      // Saved again over itself: one scene of the name, still the one switched to (#252).
      const savedAt = async () =>
        (await (await page.request.get("/api/scenes")).json()).filter((s: { name: string }) => s.name === SCENE).map((s: { saved_at: number }) => s.saved_at);
      const [first] = await savedAt();
      await expect.poll(() => Math.floor(Date.now() / 1000)).toBeGreaterThan(first);
      await row.getByTestId("scene-again").click();
      await expect(page.getByTestId("scene-name")).toHaveValue(SCENE);
      await expect(page.locator('[data-testid="draft-row"]')).toHaveCount(4);
      await page.getByTestId("scene-save").click();
      await confirm(page, new RegExp(`^Save scene “${SCENE}” with 4 rows of ${DEVICE}, over the one of .+\\?$`));
      await expect(page.getByTestId("scene-line")).toHaveText(`Saved scene “${SCENE}”`);
      await expect.poll(savedAt).toEqual([expect.any(Number)]);
      expect((await savedAt())[0]).toBeGreaterThan(first);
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

  test("leaving the page while an answer is on its way breaks nothing", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("console", (m) => {
      if (m.type() === "error") errors.push(m.text());
    });
    const answered: string[] = [];
    const waiting: (() => void)[] = [];
    for (const path of ["draft", "last"]) {
      await page.route(`**/api/scenes/${path}`, async (route) => {
        const r = await route.fetch();
        await new Promise<void>((done) => waiting.push(done));
        await route.fulfill({ response: r });
        answered.push(path);
      });
    }
    await page.goto("/#map");
    await nav(page, "scenes");
    await page.getByTestId("scene-name").fill("e2e left");
    await page.locator(`[data-testid="scene-device"][data-name="${DEVICE}"]`).click();
    await page.getByTestId("scene-draft").click();
    await expect.poll(() => waiting.length, { timeout: 20_000 }).toBe(2);
    await nav(page, "map");
    await expect(page.getByTestId("scenes-panel")).toHaveCount(0);
    waiting.forEach((go) => go());
    await expect.poll(() => answered.length).toBe(2);
    // The page still works after both answers.
    await page.unrouteAll({ behavior: "ignoreErrors" });
    await nav(page, "scenes");
    await expect(page.getByTestId("scenes-panel")).toBeVisible();
    expect(errors).toEqual([]);
  });

  // #252, owner 13.12.2026: the rig is switched while half of it is still
  // booting. A receiver off at the switch gets its rows once it comes online;
  // one that stays on keeps a change made by hand.
  test("a receiver off at the switch gets its rows when it comes online", async ({ page }) => {
    // Its waits add up to 6 min at the worst (start, off, on, the log, forget).
    test.setTimeout(420_000);
    const LATE = "dc-e2e-late";
    const NAME = "e2e late";
    const config = resolve(run, "late-device.toml");
    const state = resolve(run, "late-state.toml");
    rmSync(state, { force: true });
    writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/late-device.toml"), "utf8") + `state_file = "${state}"\n`);
    const start = () =>
      spawn(
        resolve(root, "target/debug/dstack-dev"),
        ["--config", config, "--ip", "10.199.0.3", "--clock", "system", "--control", resolve(run, "late-control.sock")],
        { stdio: "ignore" },
      );
    const late = async () =>
      (await page.request.get("/api/devices").then((r) => r.json())).devices.find((d: { name: string }) => d.name === LATE);
    const lateIn = async (ch: number) =>
      (await late())?.channels?.rx?.find((r: { channel: number }) => r.channel === ch)?.source ?? null;
    const sub = async (rx_device: string, rx_channel: number, source: { channel: string; device: string } | null) =>
      (await page.request.post("/api/subscription", { data: { rx_device, rx_channel, source } })).json();
    let child = start();
    try {
      await expect.poll(async () => (await late())?.channels?.rx?.length ?? 0, { timeout: 60_000 }).toBe(2);
      // The scene: the late one's In L from Mix L, Stage R from Mix R.
      expect((await sub(LATE, 1, { channel: "Mix L", device: DEVICE })).ok).toBe(true);
      await subscribe(page, { channel: "Mix R", device: DEVICE });
      const draft = await (await page.request.post("/api/scenes/draft", { data: { name: NAME, devices: [DEVICE, LATE] } })).json();
      expect(draft.ok).toBe(true);
      const saved = await (
        await page.request.post("/api/scenes/save", { data: { name: NAME, devices: [DEVICE, LATE], rows: draft.value.rows } })
      ).json();
      expect(saved.ok).toBe(true);
      // Both moved off the scene, and the late one switched off.
      expect((await sub(LATE, 1, null)).ok).toBe(true);
      await subscribe(page, null);
      const exited = new Promise((r) => child.once("exit", r));
      child.kill("SIGTERM");
      await exited;
      await expect.poll(async () => Boolean(await late()), { timeout: 90_000, intervals: [2_000] }).toBe(false);

      // The switch, confirmed on the page: the late one's rows cannot be set now; it waits.
      await page.goto("/#map");
      await nav(page, "scenes");
      await page.locator(`[data-testid="scene-row"][data-name="${NAME}"]`).getByTestId("scene-preview").click();
      await expect(page.getByTestId("scene-changes")).toHaveText("1 change(s)");
      await page.getByTestId("scene-switch").click();
      await confirm(page, new RegExp(`^Switch to scene “${NAME}”\\? 1 subscription\\(s\\) change`));
      await expect(page.getByTestId("scene-totals")).toContainText("1 changed, 3 kept, 2 failed");
      await expect(page.getByTestId("last-state")).toHaveText("waiting for 1 receiver(s)");
      await expect(page.getByTestId("last-waiting")).toHaveText(`Set when on: ${LATE}`);

      // It comes online with nothing on In L: the follow sets it, read back, logged.
      child = start();
      await expect.poll(() => lateIn(1), { timeout: 90_000, intervals: [2_000] }).toEqual({ channel: "Mix L", device: DEVICE });
      await expect
        .poll(
          async () =>
            (await page.request.get("/api/changes").then((r) => r.json())).find(
              (e: { kind: string; what: string; rx_label: string }) => e.kind === "scene" && e.what === "arrival" && e.rx_label === NAME,
            ) ?? null,
          { timeout: 30_000 },
        )
        .toMatchObject({ ok: true, user: `scene ${NAME} (local)` });
      const log = await page.request.get("/api/changes").then((r) => r.json());
      expect(
        log.find(
          (e: { kind: string; rx_device: string; rx_channel: number; user: string }) =>
            e.kind === "subscription" && e.rx_device === LATE && e.rx_channel === 1 && e.user === `scene ${NAME} (local)`,
        ),
      ).toMatchObject({ ok: true });
      await page.getByTestId("last-check").click();
      await expect(page.getByTestId("last-state")).toHaveText("every row is as the scene");
      await expect(page.getByTestId("last-waiting")).toHaveCount(0);
      await expect(page.locator(`[data-testid="last-arrival"][data-device="${LATE}"]`)).toContainText(
        `${LATE} came online: 1 changed, 1 kept, 0 failed · read back: 2 as the scene, 0 not`,
      );

      // A receiver that stays on keeps a change made by hand: nothing sets it back.
      expect((await sub(LATE, 1, null)).ok).toBe(true);
      await page.waitForTimeout(15_000);
      expect(await lateIn(1)).toBeNull();
      expect(console_msgs).toEqual([]);
    } finally {
      child.kill("SIGTERM");
      const left = await page.request.get("/api/scenes").then((r) => r.json());
      for (const s of left) {
        await page.request.post("/api/scenes/delete", { data: { name: s.name } });
      }
      await subscribe(page, null);
      // Forget it once it is off, so no other spec sees its box.
      for (let i = 0; i < 45 && (await late()); i++) await page.waitForTimeout(2_000);
      await page.request.post("/api/forget", { data: { device: LATE } });
    }
  });

  test("a device renamed outside dcontroller is matched, never sent to, and renamed in the scene on a confirm", async ({ page }) => {
    // #251 (SNV 12.12.2026: `mixed` named songplayer, now songplayer-snv).
    // Its waits add up to ~6 min at the worst (start, MAC, the known write, the rename, switched off, forget).
    test.setTimeout(540_000);
    const SONGS = "dc-e2e-songs";
    const RENAMED = "dc-e2e-songs-snv";
    const NAME = "e2e renamed";
    const config = resolve(run, "songs-device.toml");
    const state = resolve(run, "songs-state.toml");
    rmSync(state, { force: true });
    writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/songs-device.toml"), "utf8") + `state_file = "${state}"\n`);
    const json = async (path: string) => (await page.request.get(path)).json();
    const find = async (name: string) => ((await json("/api/devices")).devices as { name: string; address: string; channels?: any; network?: any }[]).find((d) => d.name === name);
    const sub = async (rx_device: string, rx_channel: number, source: { channel: string; device: string } | null) =>
      (await page.request.post("/api/subscription", { data: { rx_device, rx_channel, source } })).json();
    const sentSince = async (before: { kind: string }[]) =>
      newEntries(before, await json("/api/changes")).filter((e: { kind: string }) => e.kind === "subscription");
    const child = spawn(
      resolve(root, "target/debug/dstack-dev"),
      ["--config", config, "--ip", "10.199.0.3", "--clock", "system", "--control", resolve(run, "songs-control.sock")],
      { stdio: "ignore" },
    );
    let renamed = false;
    try {
      await expect.poll(async () => (await find(SONGS))?.channels?.rx?.length ?? 0, { timeout: 60_000 }).toBe(2);
      // The scene: the test device's Stage R from the songs' Out L, and the songs' In L from Mix L.
      expect((await sub(DEVICE, 2, { channel: "Out L", device: SONGS })).ok).toBe(true);
      expect((await sub(SONGS, 1, { channel: "Mix L", device: DEVICE })).ok).toBe(true);
      const draft = await (await page.request.post("/api/scenes/draft", { data: { name: NAME, devices: [DEVICE, SONGS] } })).json();
      expect(draft.ok).toBe(true);
      const saved = await (
        await page.request.post("/api/scenes/save", { data: { name: NAME, devices: [DEVICE, SONGS], rows: draft.value.rows } })
      ).json();
      expect(saved.ok).toBe(true);
      // The box knows the songs by its MAC on its ARC port: the MAC read, then one known-devices write (every 30 s).
      await expect.poll(async () => (await find(SONGS))?.network?.[0]?.mac ?? "", { timeout: 60_000 }).not.toBe("");
      await page.waitForTimeout(31_000);
      // Renamed over its ARC, as Dante Controller does; its receiver re-routed by hand, as at SNV.
      const arc = (await find(SONGS))!.address;
      expect(execFileSync(ARC, [routed.ip, arc, "device", "0", RENAMED]).toString().trim()).toBe(RENAMED);
      renamed = true;
      await expect.poll(async () => (await find(RENAMED))?.channels?.rx?.length ?? 0, { timeout: 60_000 }).toBe(2);
      expect((await sub(DEVICE, 2, { channel: "Out L", device: RENAMED })).ok).toBe(true);
      const before = await json("/api/changes");

      // The preview: the rename is matched, its rows held, no change.
      await page.goto("/#map");
      await nav(page, "scenes");
      await page.locator(`[data-testid="scene-row"][data-name="${NAME}"]`).getByTestId("scene-preview").click();
      const match = page.locator(`[data-testid="scene-renamed"][data-old="${SONGS}"]`);
      await expect(match).toHaveText(`${SONGS} → ${RENAMED}`);
      await expect(match).toHaveAttribute("data-new", RENAMED);
      await expect(match).toHaveAttribute("title", /^the same box on ARC port \d+$/);
      await expect(page.getByTestId("scene-changes")).toHaveText("0 change(s)");
      const stageR = page.locator(`[data-testid="preview-row"][data-rx="${DEVICE}/Stage R"]`);
      await expect(stageR).toHaveAttribute("data-held", "true");
      await expect(stageR).toHaveAttribute("data-change", "false");
      await expect(stageR).toContainText("not sent");
      await expect(stageR).toContainText(`source ${SONGS} is ${RENAMED} now: not sent until the scene takes the new name`);
      for (const rx of ["In L", "In R"]) {
        const r = page.locator(`[data-testid="preview-row"][data-rx="${SONGS}/${rx}"]`);
        await expect(r).toHaveAttribute("data-held", "true");
        await expect(r).toContainText(`the receiver is ${RENAMED} now: this row cannot be set until the scene takes the new name`);
      }
      await expect(page.getByTestId("scene-warning").filter({ hasText: `${SONGS} is ${RENAMED} now (renamed outside dcontroller, the same box on ARC port` })).toHaveCount(1);

      // A switch sends none of them: Stage R stays on the new name, and the songs wait under no old name.
      await page.getByTestId("scene-switch").click();
      await confirm(page, new RegExp(`^Switch to scene “${NAME}”\\? 0 subscription\\(s\\) change`));
      await expect(page.getByTestId("scene-totals")).toContainText(" 0 changed,");
      for (const rx of [`${DEVICE}/Stage R`, `${SONGS}/In L`, `${SONGS}/In R`]) {
        await expect(page.locator(`[data-testid="result-row"][data-rx="${rx}"]`).getByTestId("result-action")).toHaveText("held");
      }
      expect(await sentSince(before)).toEqual([]);
      const stage = (await find(DEVICE))!.channels.rx.find((r: { channel: number }) => r.channel === 2);
      expect(stage.source).toEqual({ channel: "Out L", device: RENAMED });
      await expect(page.getByTestId("last-state")).toHaveText(/^\d+ row\(s\) held: a name is not on the network$/);
      await expect(page.getByTestId("last-waiting")).toHaveCount(0);
      expect((await json("/api/scenes/last")).waiting).toEqual([]);

      // Saved again under the old name, the scene could not take the new one any more: refused, and the old name goes by hand (#324).
      const row = page.locator(`[data-testid="scene-row"][data-name="${NAME}"]`);
      const chip = (name: string) => page.locator(`[data-testid="scene-device"][data-name="${name}"]`);
      await row.getByTestId("scene-again").click();
      await expect(page.getByTestId("scene-draft-error")).toContainText(`${SONGS} is ${RENAMED} now`);
      await expect(chip(SONGS)).toHaveText(`${SONGS} · off`);
      await chip(SONGS).click();
      await expect(chip(SONGS)).toHaveCount(0);

      // "Use new names", confirmed: the scene takes them, logged; no device is touched.
      await page.locator(`[data-testid="scene-row"][data-name="${NAME}"]`).getByTestId("scene-preview").click();
      await page.getByTestId("scene-rename").click();
      await confirm(page, new RegExp(`^Use new names in “${NAME}”: ${SONGS} → ${RENAMED}\\? The devices are not changed\\.$`));
      await expect(page.getByTestId("scene-line")).toHaveText(`Renamed in scene “${NAME}”: ${SONGS} → ${RENAMED}`);
      await expect(page.getByTestId("scene-renamed")).toHaveCount(0);
      await expect(page.getByTestId("scene-changes")).toHaveText("0 change(s)");
      await expect(stageR).toHaveAttribute("data-held", "false");
      await expect(stageR).toContainText("unchanged");
      await expect(page.locator(`[data-testid="preview-row"][data-rx="${RENAMED}/In L"]`)).toHaveAttribute("data-held", "false");
      const scene = ((await json("/api/scenes")) as { name: string; devices: string[]; rows: any[]; addresses: any[]; saved_at: number }[]).find((s) => s.name === NAME)!;
      expect(scene.devices).toEqual([DEVICE, RENAMED]);
      expect(scene.rows.find((r) => r.rx_device === DEVICE && r.rx_channel === 2).source).toEqual({ channel: "Out L", device: RENAMED });
      expect(scene.rows.filter((r) => r.rx_device === SONGS || r.source?.device === SONGS)).toEqual([]);
      expect(scene.addresses.map((a: { device: string }) => a.device)).toContain(RENAMED);
      const log = (await json("/api/changes")) as { kind: string; what: string; rx_label: string }[];
      expect(log.find((e) => e.kind === "scene" && e.what === "rename" && e.rx_label === NAME)).toMatchObject({
        ok: true,
        user: "local",
        message: expect.stringContaining(`${SONGS} → ${RENAMED}`),
      });
      expect(await sentSince(before)).toEqual([]);
      // The last switch is checked under the new names: every row as the scene.
      await page.getByTestId("last-check").click();
      await expect(page.getByTestId("last-state")).toHaveText("every row is as the scene");

      // Switched off, it keeps its rows when the scene is saved again (#324).
      child.kill("SIGTERM");
      await expect.poll(async () => (await find(RENAMED)) === undefined, { timeout: 120_000 }).toBe(true);
      await expect(chip(RENAMED)).toHaveCount(0);
      await row.getByTestId("scene-again").click();
      await expect(chip(RENAMED)).toHaveText(`${RENAMED} · off`);
      await expect(page.locator(`[data-testid="draft-row"][data-rx^="${RENAMED}/"]`)).toHaveCount(2);
      await page.getByTestId("scene-save").click();
      await confirm(page, new RegExp(`Off the network, kept as saved: ${RENAMED}\\.$`));
      const stored = async () => ((await json("/api/scenes")) as typeof scene[]).find((s) => s.name === NAME)!;
      await expect.poll(async () => (await stored()).saved_at).not.toBe(scene.saved_at);
      expect((await stored()).rows).toEqual(scene.rows);
      expect(console_msgs).toEqual([]);
    } finally {
      if (renamed) {
        try {
          const at = (await find(RENAMED))?.address;
          if (at) execFileSync(ARC, [routed.ip, at, "device", "0", SONGS]);
        } catch {}
      }
      child.kill("SIGTERM");
      const left = await page.request.get("/api/scenes").then((r) => r.json());
      for (const s of left) {
        await page.request.post("/api/scenes/delete", { data: { name: s.name } });
      }
      await subscribe(page, null);
      for (let i = 0; i < 45 && ((await find(SONGS)) || (await find(RENAMED))); i++) await page.waitForTimeout(2_000);
      for (const name of [SONGS, RENAMED]) await page.request.post("/api/forget", { data: { device: name } });
    }
  });
});
