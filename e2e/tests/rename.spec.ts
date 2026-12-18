import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { spawn } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { nav, root, run } from "../env";

// The device global-setup.ts runs (dstack's own Dante device): ours to
// change. Every test puts the names back.
const DEVICE = "dc-e2e-device";

async function openMatrix(page: Page, device = DEVICE) {
  await page.goto("/#routing");
  const matrix = page.getByTestId("matrix");
  await expect(matrix.locator(`[data-testid="rx-device"][data-name="${device}"]`)).toBeVisible({ timeout: 30_000 });
  await expect(matrix.locator(`[data-testid="cell"][data-rx="${device}"][data-tx="${device}"]`)).not.toHaveText("", {
    timeout: 30_000,
  });
  await matrix.locator(`[data-testid="rx-device"][data-name="${device}"]`).click();
  await matrix.locator(`[data-testid="tx-device"][data-name="${device}"]`).click();
  return matrix;
}

async function labels(page: Page, device = DEVICE) {
  const api = await page.evaluate(() => fetch("/api/devices").then((r) => r.json()));
  const dev = api.devices.find((d: { name: string }) => d.name === device);
  return {
    tx: dev?.channels?.tx.map((t: { label: string }) => t.label),
    rx: dev?.channels?.rx.map((r: { label: string }) => r.label),
  };
}

async function rename(page: Page, name: string) {
  await page.getByTestId("rename-input").fill(name);
  await page.getByTestId("rename-confirm").click();
  await expect(page.getByTestId("change-result")).toHaveText(/^Done: done, read back from the device/);
  await expect(page.getByTestId("rename-dialog")).toHaveCount(0);
}

test.describe("renames", () => {
  let console_msgs: string[];

  test.beforeEach(async ({ page }) => {
    console_msgs = [];
    page.on("console", (m: ConsoleMessage) => {
      if (m.type() === "error" || m.type() === "warning") console_msgs.push(`${m.type()}: ${m.text()}`);
    });
    page.on("pageerror", (e) => console_msgs.push(`pageerror: ${e.message}`));
  });

  test("an RX channel is renamed from its row, read back, logged, and renamed back", async ({ page }) => {
    const matrix = await openMatrix(page);
    await matrix.locator(`[data-testid="rx-channel-head"][data-name="${DEVICE}/Spare 3"]`).click();
    await expect(page.getByTestId("rename-title")).toHaveText(`Rename RX channel 3 “Spare 3” of ${DEVICE}`);
    await expect(page.getByTestId("rename-input")).toHaveValue("Spare 3");
    await expect(page.getByTestId("rename-confirm")).toBeDisabled(); // same name: nothing to send
    await rename(page, "Guest Mic");
    await expect(matrix.locator(`[data-testid="rx-channel-head"][data-name="${DEVICE}/Guest Mic"]`)).toBeVisible();
    expect((await labels(page)).rx[2]).toBe("Guest Mic");

    await nav(page, "changes");
    const row = page.locator('[data-testid="change-row"]:not([data-kind="status"])').first();
    await expect(row).toContainText(`rename RX 3 @ ${DEVICE}`);
    await expect(row).toContainText("Spare 3");
    await expect(row).toContainText("Guest Mic");

    await nav(page, "routing");
    await matrix.locator(`[data-testid="rx-channel-head"][data-name="${DEVICE}/Guest Mic"]`).click();
    await rename(page, "Spare 3");
    expect((await labels(page)).rx[2]).toBe("Spare 3");
    expect(console_msgs).toEqual([]);
  });

  // #164: a saved scene keeps each receiver channel's label; a rename's
  // label goes into the rows of that channel (its preview compares them).
  test("an RX label rename takes the saved scene rows of its channel along, and back", async ({ page }) => {
    const SCENE = "e2e rx label";
    const post = (path: string, data: unknown) => page.request.post(path, { data }).then((r) => r.json());
    const rowLabel = async () =>
      (await page.request.get("/api/scenes").then((r) => r.json()))
        .find((s: { name: string }) => s.name === SCENE)
        ?.rows.find((r: { rx_device: string; rx_channel: number }) => r.rx_device === DEVICE && r.rx_channel === 3)?.rx_label;
    const matrix = await openMatrix(page);
    const draft = await post("/api/scenes/draft", { name: SCENE, devices: [DEVICE] });
    expect(draft.ok, draft.message).toBe(true);
    const saved = await post("/api/scenes/save", { name: SCENE, devices: [DEVICE], rows: draft.value.rows });
    expect(saved.ok, saved.message).toBe(true);
    try {
      expect(await rowLabel()).toBe("Spare 3");
      await matrix.locator(`[data-testid="rx-channel-head"][data-name="${DEVICE}/Spare 3"]`).click();
      await rename(page, "Guest Mic");
      await expect(page.getByTestId("change-result")).toContainText(`scene rows ${SCENE} 1`);
      expect(await rowLabel()).toBe("Guest Mic");

      await nav(page, "changes");
      const row = page.locator('[data-testid="change-row"]:not([data-kind="status"])').first();
      await expect(row).toContainText(`scene rows of RX 3 @ ${DEVICE} take its label`);

      // A reset from "Guest Mic": the rows take the default as the device
      // reads it back (the test device's is its configured "Spare 3").
      const reset = await post("/api/rename", { device: DEVICE, target: { rx: 3 }, name: null });
      expect(reset.ok, reset.message).toBe(true);
      const byDefault = (await labels(page)).rx[2];
      expect(byDefault).not.toBe("Guest Mic");
      expect(reset.message).toContain(`read back from the device: ${byDefault}`);
      expect(reset.message).toContain(`scene rows ${SCENE} 1`);
      expect(await rowLabel()).toBe(byDefault);
    } finally {
      if ((await labels(page)).rx[2] !== "Spare 3") {
        await post("/api/rename", { device: DEVICE, target: { rx: 3 }, name: "Spare 3" });
      }
      await page.request.post("/api/scenes/delete", { data: { name: SCENE } });
    }
    expect(console_msgs).toEqual([]);
  });

  // #164: a TX label is carried along: the dialog lists its subscriptions,
  // asks the plan on Next and sends nothing on Cancel or Back.
  test("a TX channel rename lists its subscriptions and plans first; cancel sends nothing", async ({ page }) => {
    const matrix = await openMatrix(page);
    await matrix.locator(`[data-testid="tx-channel-head"][data-name="${DEVICE}/Mix L"]`).click();
    await expect(page.getByTestId("rename-affected")).toContainText(`1 subscription(s) on this label`);
    await expect(page.getByTestId("rename-affected")).toContainText(`${DEVICE} 1 · Stage L`);
    await expect(page.getByTestId("rename-plan")).toBeDisabled(); // same label: nothing to plan
    await page.getByTestId("rename-input").fill("Main L");
    await page.getByTestId("rename-plan").click();
    await expect(page.getByTestId("rename-title")).toHaveText(`Rename TX 1 “Mix L” of ${DEVICE} to “Main L”?`, {
      timeout: 30_000,
    });
    await expect(page.getByTestId("rename-plan-sub")).toHaveText([`${DEVICE} 1 · Stage L ← ${DEVICE} 1 · Main L`]);
    await page.getByTestId("rename-back").click();
    await expect(page.getByTestId("rename-input")).toHaveValue("Main L");
    await page.getByTestId("rename-cancel").click();
    await expect(page.getByTestId("rename-dialog")).toHaveCount(0);
    expect((await labels(page)).tx[0]).toBe("Mix L");

    // An unused TX channel: no list; renamed and back through the plan.
    const carry = async (from: string, to: string) => {
      await matrix.locator(`[data-testid="tx-channel-head"][data-name="${DEVICE}/${from}"]`).click();
      await expect(page.getByTestId("rename-affected")).toHaveCount(0);
      await page.getByTestId("rename-input").fill(to);
      await page.getByTestId("rename-plan").click();
      await expect(page.getByTestId("rename-plan-subs")).toHaveText("none", { timeout: 30_000 });
      await expect(page.getByTestId("rename-plan-scenes")).toHaveText("none");
      await page.getByTestId("rename-carry-confirm").click();
      await expect(page.getByTestId("change-result")).toHaveText(
        `Done: ${DEVICE} 3 · ${from} is ${to} now: 0 subscription(s) read back, scene rows none`,
        { timeout: 30_000 },
      );
      await expect(page.getByTestId("rename-dialog")).toHaveCount(0);
    };
    await carry("Talkback", "TB");
    expect((await labels(page)).tx[2]).toBe("TB");
    await carry("TB", "Talkback");
    expect((await labels(page)).tx[2]).toBe("Talkback");
    // A name Dante refuses is refused before anything is sent.
    await matrix.locator(`[data-testid="tx-channel-head"][data-name="${DEVICE}/Talkback"]`).click();
    await page.getByTestId("rename-input").fill("Talk.back");
    await page.getByTestId("rename-plan").click();
    await expect(page.getByTestId("change-result")).toContainText("Not changed: not a Dante channel name");
    await page.getByTestId("rename-cancel").click();
    expect((await labels(page)).tx[2]).toBe("Talkback");
    expect(console_msgs).toEqual([]);
  });

  // #164: a device rename carries along its receivers' subscriptions (a
  // second dstack device listens to the test device), its place on the Map,
  // the scenes that name it and its latency history; a plan that moved
  // since the confirm is refused with nothing changed; and back.
  test("a device rename carries its listener, place, scene and history along, and back", async ({ page }) => {
    test.setTimeout(300_000);
    const LISTENER = "dc-e2e-listener";
    const NEW = "dc-e2e-carried";
    const SCENE = "e2e carry";
    const PLACE = "E2E carry";
    const api = (path: string) => page.request.get(path).then((r) => r.json());
    const post = (path: string, data: unknown) => page.request.post(path, { data }).then((r) => r.json());
    const device = async (name: string) =>
      (await api("/api/devices")).devices.find((d: { name: string }) => d.name === name);
    const listenerIn = async () => {
      const r = (await device(LISTENER))?.channels?.rx?.find((c: { channel: number }) => c.channel === 1);
      return r?.source ? `${r.source.channel}@${r.source.device} ${r.state}` : "none";
    };
    const carry = async (from: string, to: string) => {
      const plan = await post("/api/rename/device/plan", { device: from, name: to });
      expect(plan.ok, plan.message).toBe(true);
      const r = await post("/api/rename/device", plan.value);
      expect(r.ok, r.message).toBe(true);
      return r.value;
    };

    // Read before the spawn: an await between spawn() and its "spawn" listener misses the event.
    const placeBefore =
      (await api("/api/places")).places.find((p: { device: string }) => p.device === DEVICE)?.place ?? "";
    const config = resolve(run, "listener-device.toml");
    const state = resolve(run, "listener-state.toml");
    rmSync(state, { force: true });
    writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/listener-device.toml"), "utf8") + `state_file = "${state}"\n`);
    const child = spawn(
      resolve(root, "target/debug/dstack-dev"),
      ["--config", config, "--ip", "10.199.0.3", "--clock", "system", "--control", resolve(run, "listener-control.sock")],
      { stdio: "ignore" },
    );
    const spawnError = new Promise<never>((_, fail) => child.once("error", fail));
    spawnError.catch(() => {});
    try {
      await Promise.race([new Promise((ok) => child.once("spawn", ok)), spawnError]);
      await expect.poll(async () => (await device(LISTENER))?.channels?.rx?.length ?? 0, { timeout: 60_000 }).toBe(2);
      expect((await post("/api/subscription", { rx_device: LISTENER, rx_channel: 1, source: { channel: "Mix L", device: DEVICE } })).ok).toBe(true);
      await expect.poll(listenerIn, { timeout: 60_000 }).toBe(`Mix L@${DEVICE} connected`);
      expect((await page.request.post("/api/place", { data: { device: DEVICE, place: PLACE } })).status()).toBe(200);
      const draft = await post("/api/scenes/draft", { name: SCENE, devices: [LISTENER] });
      expect(draft.ok, draft.message).toBe(true);
      const saved = await post("/api/scenes/save", { name: SCENE, devices: [LISTENER], rows: draft.value.rows });
      expect(saved.ok, saved.message).toBe(true);
      // The test device has been heard as a receiver since the suite began.
      await expect.poll(async () => (await api(`/api/history/${DEVICE}`)).flows.length, { timeout: 40_000 }).toBeGreaterThan(0);

      // The dialog: a name, then the plan; Back and Cancel send nothing.
      await page.goto(`/#map/device/${DEVICE}`);
      const card = page.getByTestId("map-device-body");
      await expect(page.getByTestId("map-what")).toContainText("4 TX · 4 RX", { timeout: 30_000 });
      await card.getByTestId("rename-device").click();
      await expect(page.getByTestId("rename-title")).toHaveText(`Rename device ${DEVICE}`);
      await expect(page.getByTestId("rename-reset")).toHaveCount(0);
      await expect(page.getByTestId("rename-plan")).toBeDisabled(); // same name: nothing to plan
      await page.getByTestId("rename-input").fill(NEW);
      await page.getByTestId("rename-plan").click();
      await expect(page.getByTestId("rename-title")).toHaveText(`Rename device ${DEVICE} to ${NEW}?`, { timeout: 30_000 });
      const subs = page.getByTestId("rename-plan-sub");
      await expect(subs.filter({ hasText: `${LISTENER} 1 · In L ← ${NEW} 1 · Mix L` })).toHaveCount(1);
      await expect(subs.filter({ hasText: `${DEVICE} 1 · Stage L ← ${NEW} 1 · Mix L` })).toHaveCount(1);
      await expect(page.getByTestId("rename-plan-scenes")).toContainText(`${SCENE} (1)`);
      await expect(page.getByTestId("rename-plan-place")).toHaveText(PLACE);
      // Its Map setting moves with it too (#255); nothing set: always.
      await expect(page.getByTestId("rename-plan-show")).toHaveText("always");
      await expect(page.getByTestId("rename-plan-history")).toContainText("latency as receiver");
      await page.getByTestId("rename-back").click();
      await expect(page.getByTestId("rename-input")).toHaveValue(NEW);
      await page.getByTestId("rename-cancel").click();
      await expect(page.getByTestId("rename-dialog")).toHaveCount(0);
      expect(await device(DEVICE)).toBeTruthy();

      // Confirmed: renamed, the listener follows, read back connected.
      await card.getByTestId("rename-device").click();
      await page.getByTestId("rename-input").fill(NEW);
      await page.getByTestId("rename-plan").click();
      await expect(page.getByTestId("rename-carry-confirm")).toBeEnabled({ timeout: 30_000 });
      const renamedAt = Math.floor(Date.now() / 1000);
      await page.getByTestId("rename-carry-confirm").click();
      await expect(page.getByTestId("change-result")).toHaveText(
        new RegExp(`^Done: ${DEVICE} is ${NEW} now: \\d+ subscription\\(s\\) read back, scenes .*${SCENE} \\(1\\).*, place ${PLACE}$`),
        { timeout: 90_000 },
      );
      await expect(page.getByTestId("rename-dialog")).toHaveCount(0);
      await expect(page).toHaveURL(new RegExp(`#map/device/${NEW}$`));
      await expect(page.getByTestId("map-title")).toHaveText(NEW, { timeout: 30_000 });
      await expect.poll(listenerIn, { timeout: 30_000 }).toBe(`Mix L@${NEW} connected`);
      const after = await api("/api/places");
      expect(after.places.find((p: { device: string }) => p.device === NEW)?.place).toBe(PLACE);
      expect(after.places.some((p: { device: string }) => p.device === DEVICE)).toBe(false);
      const scene = (await api("/api/scenes")).find((s: { name: string }) => s.name === SCENE);
      expect(scene.rows.find((r: { rx_channel: number }) => r.rx_channel === 1).source).toEqual({ channel: "Mix L", device: NEW });
      // Its latency history from before the rename is under the new name.
      const h = await api(`/api/history/${NEW}?from=${renamedAt - 600}&to=${renamedAt - 2}`);
      expect(h.flows.length).toBeGreaterThan(0);
      expect(h.flows.some((f: { max_us: (number | null)[] }) => f.max_us.some((v) => v !== null))).toBe(true);
      expect(h.source_order).toContain(NEW);
      expect(h.source_order).not.toContain(DEVICE);
      const log = (await api("/api/changes")).filter((e: { kind: string }) => e.kind !== "status");
      const entry = log.find((e: { kind: string; what: string }) => e.kind === "rename" && e.what === "carry");
      expect(entry).toMatchObject({ user: "local", ok: true, rx_device: DEVICE, name_asked: NEW, name_after: NEW });
      expect(entry.message).toContain(`place ${PLACE}`);
      expect(
        log.some(
          (e: { kind: string; rx_device: string; requested: { device: string } | null; ok: boolean }) =>
            e.kind === "subscription" && e.rx_device === LISTENER && e.requested?.device === NEW && e.ok,
        ),
      ).toBe(true);
      await nav(page, "changes");
      await expect(page.locator('[data-testid="change-row"][data-kind="rename"]').first()).toContainText(
        `rename device ${DEVICE}, carried along`,
      );

      // A plan that moved before the confirm is refused, nothing changed.
      const back = await post("/api/rename/device/plan", { device: NEW, name: DEVICE });
      expect(back.ok, back.message).toBe(true);
      expect((await post("/api/subscription", { rx_device: LISTENER, rx_channel: 1, source: null })).ok).toBe(true);
      const refused = await post("/api/rename/device", back.value);
      expect(refused.ok).toBe(false);
      expect(refused.message).toMatch(/^the subscriptions to dc-e2e-carried changed since the plan .*nothing changed$/);
      expect(await device(NEW)).toBeTruthy();
      expect((await post("/api/subscription", { rx_device: LISTENER, rx_channel: 1, source: { channel: "Mix L", device: NEW } })).ok).toBe(true);
      await expect.poll(listenerIn, { timeout: 60_000 }).toBe(`Mix L@${NEW} connected`);

      // And back, through the API: everything returns to the old name.
      const r = await carry(NEW, DEVICE);
      expect(r.name).toBe(DEVICE);
      expect(r.rows.every((x: { ok: boolean }) => x.ok)).toBe(true);
      await expect.poll(listenerIn, { timeout: 30_000 }).toBe(`Mix L@${DEVICE} connected`);
      expect((await api("/api/places")).places.find((p: { device: string }) => p.device === DEVICE)?.place).toBe(PLACE);
      await page.goto("/#map/devices");
      await expect(page.locator(`[data-testid="map-device-row"][data-name="${DEVICE}"]`)).toContainText("4 TX · 4 RX", { timeout: 30_000 });
      await expect(page.locator(`[data-testid="map-device-row"][data-name="${NEW}"]`)).toHaveCount(0, { timeout: 30_000 });
    } finally {
      // Whatever happened, the test device gets its name back.
      if (await device(NEW)) await carry(NEW, DEVICE).catch(() => {});
      await post("/api/subscription", { rx_device: LISTENER, rx_channel: 1, source: null }).catch(() => {});
      await post("/api/scenes/delete", { name: SCENE }).catch(() => {});
      await page.request.post("/api/place", { data: { device: DEVICE, place: placeBefore } });
      if (child.exitCode === null && child.pid !== undefined) {
        const exited = new Promise((x) => child.once("exit", x));
        child.kill("SIGTERM");
        await Promise.race([exited, spawnError]);
      }
      await expect
        .poll(async () => Boolean(await device(LISTENER)), { timeout: 90_000, intervals: [2_000] })
        .toBe(false);
      await page.request.post("/api/forget", { data: { device: LISTENER } });
    }
    expect(console_msgs).toEqual([]);
  });

  // #164: a TX label rename carries a receiver subscribed to it (a second
  // dstack device listens to the test device's Talkback) and a saved
  // scene's row naming it to the new label; a receiver already on the new
  // label (left there unresolved) is listed apart, sent nothing, and hears
  // the channel once it is renamed; and back.
  test("a TX channel rename carries its listener and scene row along, and back", async ({ page }) => {
    test.setTimeout(300_000);
    const LISTENER = "dc-e2e-listener";
    const OLD = "Talkback";
    const NEW = "TB carried";
    const SCENE = "e2e carry tx";
    const api = (path: string) => page.request.get(path).then((r) => r.json());
    const post = (path: string, data: unknown) => page.request.post(path, { data }).then((r) => r.json());
    const device = async (name: string) =>
      (await api("/api/devices")).devices.find((d: { name: string }) => d.name === name);
    const listenerIn = async (ch = 1) => {
      const r = (await device(LISTENER))?.channels?.rx?.find((c: { channel: number }) => c.channel === ch);
      return r?.source ? `${r.source.channel}@${r.source.device} ${r.state}` : "none";
    };
    // The subscription changes logged for the listener's RX 2.
    const sentTo2 = async () =>
      (await api("/api/changes")).filter(
        (e: { kind: string; rx_device: string; rx_channel: number }) =>
          e.kind === "subscription" && e.rx_device === LISTENER && e.rx_channel === 2,
      ).length;
    const label3 = async () => (await device(DEVICE))?.channels?.tx?.find((t: { channel: number }) => t.channel === 3)?.label;
    const sceneRow = async () =>
      (await api("/api/scenes"))
        .find((s: { name: string }) => s.name === SCENE)
        ?.rows.find((r: { rx_device: string; rx_channel: number }) => r.rx_device === LISTENER && r.rx_channel === 1)?.source;
    const carry = async (from: string, to: string) => {
      const plan = await post("/api/rename/channel/plan", { device: DEVICE, channel: 3, name: to });
      expect(plan.ok, plan.message).toBe(true);
      expect(plan.value.label).toBe(from);
      const r = await post("/api/rename/channel", plan.value);
      expect(r.ok, r.message).toBe(true);
      return r.value;
    };

    // Read before the spawn: an await between spawn() and its "spawn" listener misses the event.
    await expect.poll(label3, { timeout: 60_000 }).toBe(OLD);
    const config = resolve(run, "listener-device.toml");
    const state = resolve(run, "listener-state.toml");
    rmSync(state, { force: true });
    writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/listener-device.toml"), "utf8") + `state_file = "${state}"\n`);
    const child = spawn(
      resolve(root, "target/debug/dstack-dev"),
      ["--config", config, "--ip", "10.199.0.3", "--clock", "system", "--control", resolve(run, "listener-control.sock")],
      { stdio: "ignore" },
    );
    const spawnError = new Promise<never>((_, fail) => child.once("error", fail));
    spawnError.catch(() => {});
    try {
      await Promise.race([new Promise((ok) => child.once("spawn", ok)), spawnError]);
      await expect.poll(async () => (await device(LISTENER))?.channels?.rx?.length ?? 0, { timeout: 60_000 }).toBe(2);
      expect((await post("/api/subscription", { rx_device: LISTENER, rx_channel: 1, source: { channel: OLD, device: DEVICE } })).ok).toBe(true);
      await expect.poll(listenerIn, { timeout: 60_000 }).toBe(`${OLD}@${DEVICE} connected`);
      // RX 2 on the new label already: nothing at the test device has it yet.
      expect((await post("/api/subscription", { rx_device: LISTENER, rx_channel: 2, source: { channel: NEW, device: DEVICE } })).ok).toBe(true);
      await expect.poll(() => listenerIn(2), { timeout: 30_000 }).toMatch(new RegExp(`^${NEW}@${DEVICE} `));
      const draft = await post("/api/scenes/draft", { name: SCENE, devices: [LISTENER] });
      expect(draft.ok, draft.message).toBe(true);
      const saved = await post("/api/scenes/save", { name: SCENE, devices: [LISTENER], rows: draft.value.rows });
      expect(saved.ok, saved.message).toBe(true);
      expect(await sceneRow()).toEqual({ channel: OLD, device: DEVICE });

      // The scene's preview says the row whose source label the device
      // does not have yet (#164: a switch would leave it unresolved).
      await page.goto("/#map");
      await nav(page, "scenes");
      await page.locator(`[data-testid="scene-row"][data-name="${SCENE}"]`).getByTestId("scene-preview").click();
      const missing = `${DEVICE} has no TX channel "${NEW}" now: the subscription will stay unresolved`;
      await expect(page.locator(`[data-testid="preview-row"][data-rx="${LISTENER}/In R"]`)).toContainText(missing, {
        timeout: 30_000,
      });
      await expect(page.getByTestId("scene-warning").filter({ hasText: missing })).toHaveCount(1);
      await expect(page.locator(`[data-testid="preview-row"][data-rx="${LISTENER}/In L"]`)).not.toContainText("has no TX channel");

      // The dialog from the TX channel's head: its subscription, then the plan.
      await page.goto("/#routing");
      const matrix = page.getByTestId("matrix");
      await expect(matrix.locator(`[data-testid="rx-device"][data-name="${LISTENER}"]`)).toBeVisible({ timeout: 30_000 });
      await matrix.locator(`[data-testid="rx-device"][data-name="${LISTENER}"]`).click();
      await matrix.locator(`[data-testid="tx-device"][data-name="${DEVICE}"]`).click();
      await matrix.locator(`[data-testid="tx-channel-head"][data-name="${DEVICE}/${OLD}"]`).click();
      await expect(page.getByTestId("rename-affected")).toContainText(`${LISTENER} 1 · In L`);
      await page.getByTestId("rename-input").fill(NEW);
      await page.getByTestId("rename-plan").click();
      await expect(page.getByTestId("rename-title")).toHaveText(`Rename TX 3 “${OLD}” of ${DEVICE} to “${NEW}”?`, {
        timeout: 30_000,
      });
      await expect(page.getByTestId("rename-plan-sub")).toHaveText([`${LISTENER} 1 · In L ← ${DEVICE} 3 · ${NEW}`]);
      await expect(page.getByTestId("rename-plan-scenes")).toHaveText(`${SCENE} (1)`);
      await expect(page.getByTestId("rename-plan-off")).toHaveCount(0);
      // Apart: RX 2 already on the new label, and the scene's row naming it.
      await expect(page.getByTestId("rename-plan-joining").locator("xpath=preceding-sibling::h4[1]")).toHaveText(
        `Already on “${NEW}” (1)`,
      );
      await expect(page.getByTestId("rename-plan-join")).toHaveCount(1);
      await expect(page.getByTestId("rename-plan-join")).toContainText(`${LISTENER} 2 · In R ← ${DEVICE} 3 · ${NEW}`);
      await expect(page.getByTestId("rename-plan-joining-scenes")).toHaveText(`${SCENE} (1)`);
      const sentBefore = await sentTo2();

      // Confirmed: renamed, the listener follows, read back connected.
      await page.getByTestId("rename-carry-confirm").click();
      await expect(page.getByTestId("change-result")).toHaveText(
        `Done: ${DEVICE} 3 · ${OLD} is ${NEW} now: 1 subscription(s) read back, scene rows ${SCENE} (1)`,
        { timeout: 90_000 },
      );
      await expect(page.getByTestId("rename-dialog")).toHaveCount(0);
      // In the page: the new head, and the listener's cell under it connected.
      const cell = matrix.locator(`[data-testid="cell"][data-rx="${LISTENER}/In L"][data-tx="${DEVICE}/${NEW}"]`);
      await expect(cell).toHaveText("●", { timeout: 30_000 });
      await expect(cell).toHaveClass(/\bok\b/, { timeout: 30_000 });
      await expect(matrix.locator(`[data-testid="tx-channel-head"][data-name="${DEVICE}/${OLD}"]`)).toHaveCount(0);
      // Through the API: the label, the listener and the scene row.
      expect(await label3()).toBe(NEW);
      await expect.poll(listenerIn, { timeout: 30_000 }).toBe(`${NEW}@${DEVICE} connected`);
      // RX 2 was sent nothing and hears the renamed channel now.
      expect(await sentTo2()).toBe(sentBefore);
      await expect.poll(() => listenerIn(2), { timeout: 60_000 }).toBe(`${NEW}@${DEVICE} connected`);
      expect(await sceneRow()).toEqual({ channel: NEW, device: DEVICE });
      const log = (await api("/api/changes")).filter((e: { kind: string }) => e.kind !== "status");
      const entry = log.find((e: { kind: string; what: string }) => e.kind === "rename" && e.what === "carry tx");
      expect(entry).toMatchObject({
        user: "local",
        ok: true,
        rx_device: DEVICE,
        rx_channel: 3,
        name_before: OLD,
        name_asked: NEW,
        name_after: NEW,
      });
      expect(entry.message).toContain(`scene rows ${SCENE} 1`);
      expect(
        log.some(
          (e: { kind: string; rx_device: string; rx_channel: number; requested: { channel: string; device: string } | null; ok: boolean }) =>
            e.kind === "subscription" && e.rx_device === LISTENER && e.rx_channel === 1 && e.requested?.channel === NEW && e.ok,
        ),
      ).toBe(true);
      await nav(page, "changes");
      await expect(page.locator('[data-testid="change-row"][data-kind="rename"]').first()).toContainText(
        `rename TX 3 @ ${DEVICE}, carried along`,
      );

      // Back by a reset to the default (#164): the test device's default
      // TX 3 label is "Talkback" (its config). The plan cannot know it; the
      // run reads it back and carries both listener channels (RX 2 joined
      // above) and both scene rows to it.
      await page.goto("/#routing");
      // A fresh page: the matrix keeps its opened devices across a hash
      // change, and a click would close them.
      await page.reload();
      await expect(matrix.locator(`[data-testid="rx-device"][data-name="${LISTENER}"]`)).toBeVisible({ timeout: 30_000 });
      await matrix.locator(`[data-testid="rx-device"][data-name="${LISTENER}"]`).click();
      await matrix.locator(`[data-testid="tx-device"][data-name="${DEVICE}"]`).click();
      await matrix.locator(`[data-testid="tx-channel-head"][data-name="${DEVICE}/${NEW}"]`).click();
      await page.getByTestId("rename-reset").click();
      await expect(page.getByTestId("rename-title")).toHaveText(`Reset TX 3 “${NEW}” of ${DEVICE} to its default?`, {
        timeout: 30_000,
      });
      await expect(page.getByTestId("rename-plan-sub")).toHaveText([
        `${LISTENER} 1 · In L ← ${DEVICE} 3 · (its default)`,
        `${LISTENER} 2 · In R ← ${DEVICE} 3 · (its default)`,
      ]);
      await expect(page.getByTestId("rename-plan-scenes")).toHaveText(`${SCENE} (2)`);
      await page.getByTestId("rename-carry-confirm").click();
      await expect(page.getByTestId("change-result")).toHaveText(
        `Done: ${DEVICE} 3 · ${NEW} is ${OLD} now: 2 subscription(s) read back, scene rows ${SCENE} (2)`,
        { timeout: 90_000 },
      );
      await expect.poll(label3, { timeout: 30_000 }).toBe(OLD);
      await expect.poll(listenerIn, { timeout: 30_000 }).toBe(`${OLD}@${DEVICE} connected`);
      await expect.poll(() => listenerIn(2), { timeout: 30_000 }).toBe(`${OLD}@${DEVICE} connected`);
      expect(await sceneRow()).toEqual({ channel: OLD, device: DEVICE });
      // The reset itself is logged as every rename: asked no name.
      const resets = (await api("/api/changes")).filter(
        (e: { kind: string; name_before: string; name_asked: string | null; name_after: string; ok: boolean }) =>
          e.kind === "rename" && e.name_before === NEW && e.name_asked === null && e.name_after === OLD && e.ok,
      );
      expect(resets.length).toBeGreaterThan(0);
      // A reset of a channel at its default already: nothing to carry.
      const again = await post("/api/rename/channel/plan", { device: DEVICE, channel: 3, name: "", reset: true });
      expect(again.ok, again.message).toBe(true);
      const same = await post("/api/rename/channel", again.value);
      expect(same.ok, same.message).toBe(true);
      expect(same.value.name).toBe(OLD);
      expect(same.value.steps.map((x: { what: string }) => x.what)).toEqual(["reset"]);
    } finally {
      // Whatever happened, the test device's TX 3 gets its label back.
      const at = await label3();
      if (at && at !== OLD) await carry(at, OLD).catch(() => {});
      for (const ch of [1, 2]) await post("/api/subscription", { rx_device: LISTENER, rx_channel: ch, source: null }).catch(() => {});
      await post("/api/scenes/delete", { name: SCENE }).catch(() => {});
      if (child.exitCode === null && child.pid !== undefined) {
        const exited = new Promise((x) => child.once("exit", x));
        child.kill("SIGTERM");
        await Promise.race([exited, spawnError]);
      }
      await expect
        .poll(async () => Boolean(await device(LISTENER)), { timeout: 90_000, intervals: [2_000] })
        .toBe(false);
      await page.request.post("/api/forget", { data: { device: LISTENER } });
    }
    expect(await label3()).toBe(OLD);
    expect(console_msgs).toEqual([]);
  });

  // #164: a run whose rename back failed (the device kept the new name,
  // its receivers went on to it) must not read as "put back", and the card
  // follows the name. dstack-dev never refuses a rename back, so the real
  // run's answer is passed on with that one outcome: it really is the new
  // name, then the spec carries it back.
  test("a run that keeps the new name says so and the card follows it", async ({ page }) => {
    test.setTimeout(180_000);
    const NEW = "dc-e2e-kept";
    const api = (path: string) => page.request.get(path).then((r) => r.json());
    const post = (path: string, data: unknown) => page.request.post(path, { data }).then((r) => r.json());
    const listed = async (name: string) =>
      (await api("/api/devices")).devices.some((d: { name: string }) => d.name === name);
    await page.route("**/api/rename/device", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      json.value.ok = false;
      json.value.restored = true;
      json.value.kept_new = true;
      json.value.steps.push(
        { what: "restore name", ok: false, message: "device refused: busy" },
        { what: "restore store", ok: true, message: "place none; scenes none" },
        { what: "restore read back", ok: true, message: `1 subscription(s) at ${NEW}, the name was not put back` },
      );
      await route.fulfill({ response, json });
    });
    try {
      await page.goto(`/#map/device/${DEVICE}`);
      const card = page.getByTestId("map-device-body");
      await expect(page.getByTestId("map-what")).toContainText("4 TX · 4 RX", { timeout: 30_000 });
      await card.getByTestId("rename-device").click();
      await page.getByTestId("rename-input").fill(NEW);
      await page.getByTestId("rename-plan").click();
      await expect(page.getByTestId("rename-carry-confirm")).toBeEnabled({ timeout: 30_000 });
      await page.getByTestId("rename-carry-confirm").click();
      await expect(page.getByTestId("change-result")).toContainText(
        `not put back, the device stays ${NEW}: device refused: busy; place none; scenes none; 1 subscription(s) at ${NEW}, the name was not put back`,
        { timeout: 90_000 },
      );
      await expect(page.getByTestId("change-result")).not.toContainText("put back only in part");
      await expect(page).toHaveURL(new RegExp(`#map/device/${NEW}$`));
      await expect(page.getByTestId("map-title")).toHaveText(NEW, { timeout: 30_000 });
    } finally {
      await page.unroute("**/api/rename/device");
      if (await listed(NEW)) {
        const plan = await post("/api/rename/device/plan", { device: NEW, name: DEVICE });
        if (plan.ok) await post("/api/rename/device", plan.value);
      }
      await expect.poll(() => listed(DEVICE), { timeout: 60_000 }).toBe(true);
    }
    expect(console_msgs).toEqual([]);
  });
});
