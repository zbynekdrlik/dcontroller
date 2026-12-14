import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { FAR, nav, root, routed, run } from "../env";

// A far bridge's Dante name (#217, design v3, dstack v0.6.268): the bridge
// renames itself and keeps the name; the receivers on the old name are
// re-routed only on a user's confirmation. `examples/far_send ... rename`
// asks what dtray's Rename… dialog asks; `examples/arc_rename ... device`
// renames the bridge from outside, as Dante Controller does.
const SEND = resolve(root, "target/debug/examples/far_send");
const ARC = resolve(root, "target/debug/examples/arc_rename");
const DEVICE = "dc-e2e-device";
const RX = 3;
const RECEIVER = `${DEVICE} 3 · Spare 3`;
const NEW = "e2e-nb-studio";
const OUTSIDE = "e2e-nb-outside";
// The bridge's place on the Map and a scene naming it (#217): the place
// follows a rename at once, the scene only the confirmed re-route.
const PLACE = "E2E far";
const SCENE = "e2e far rename";
// The bridge's own ARC (its ports [4441, 8801, 4456] in the suite's config).
const BRIDGE_ARC = `${routed.ip}:4441`;

// What the stand-in sender printed once it ended.
function send(seconds: number, ...extra: string[]): Promise<string> {
  const args = [`${FAR.senderIp}:0`, FAR.stream, String(seconds), ...extra];
  return new Promise((ok, fail) => {
    const c = spawn(SEND, args, { stdio: ["ignore", "pipe", "pipe"] });
    let out = "";
    let err = "";
    c.stdout.on("data", (d: Buffer) => (out += d.toString()));
    c.stderr.on("data", (d: Buffer) => (err += d.toString()));
    c.once("error", fail);
    c.once("close", (code) => (code === 0 ? ok(out) : fail(new Error(`far_send exited with ${code}: ${err}`))));
  });
}

// The stand-in sender, calling `onPlan` once its plan is answered (the
// rename goes `after` seconds later): what it printed once it ended.
function sendWith(seconds: number, onPlan: () => Promise<unknown>, ...extra: string[]): Promise<string> {
  const args = [`${FAR.senderIp}:0`, FAR.stream, String(seconds), ...extra];
  return new Promise((ok, fail) => {
    const c = spawn(SEND, args, { stdio: ["ignore", "pipe", "pipe"] });
    let out = "";
    let err = "";
    let planned: Promise<unknown> = Promise.resolve();
    c.stdout.on("data", (d: Buffer) => {
      const was = out;
      out += d.toString();
      if (!was.includes("plan ") && out.includes("plan ")) planned = onPlan();
    });
    c.stderr.on("data", (d: Buffer) => (err += d.toString()));
    c.once("error", fail);
    c.once("close", (code) =>
      planned.then(() => (code === 0 ? ok(out) : fail(new Error(`far_send exited with ${code}: ${err}`))), fail),
    );
  });
}

// The `plan {json}` or `renamed {json}` line of a run.
function answer(out: string, what: "plan" | "renamed"): any {
  const line = out.split("\n").find((l) => l.startsWith(`${what} `));
  if (!line) throw new Error(`no ${what} line in: ${out}`);
  return JSON.parse(line.slice(what.length + 1));
}

function watch(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

const api = (page: Page) => ({
  far: async () => (await (await page.request.get("/api/far")).json()).bridges[0],
  places: async (): Promise<Record<string, string>> =>
    Object.fromEntries(((await (await page.request.get("/api/places")).json()).places as any[]).map((p) => [p.device, p.place])),
  // The scene's row of the test device's RX 3: its source device.
  sceneSource: async () => {
    const s = ((await (await page.request.get("/api/scenes")).json()) as any[]).find((x) => x.name === SCENE);
    return s?.rows?.find((r: any) => r.rx_device === DEVICE && r.rx_channel === RX)?.source?.device ?? null;
  },
  devices: async () => (await (await page.request.get("/api/devices")).json()) as any,
  changes: async () => (await (await page.request.get("/api/changes")).json()) as any[],
  // The test device's RX 3 source, `channel@device`.
  source: async () => {
    const d = (await (await page.request.get("/api/devices")).json()).devices.find((x: any) => x.name === DEVICE);
    const s = d?.channels?.rx?.find((r: any) => r.channel === RX)?.source;
    return s ? `${s.channel}@${s.device}` : null;
  },
  subscribe: (device: string | null) =>
    page.request.post("/api/subscription", {
      data: { rx_device: DEVICE, rx_channel: RX, source: device ? { channel: "L", device } : null },
    }),
});

// Everything back as the other specs expect it: RX 3 free, the bridge
// stopped under its config name, no box left of any of its names.
async function restore(page: Page) {
  const a = api(page);
  await a.subscribe(null);
  await page.request.post("/api/scenes/delete", { data: { name: SCENE } });
  await page.request.post("/api/far", { data: { sender: FAR.sender, action: "stop" } });
  const names = [FAR.device, NEW, OUTSIDE];
  await expect
    .poll(async () => (await a.devices()).devices.filter((d: any) => names.includes(d.name)).length, {
      timeout: 120_000,
      intervals: [2_000],
    })
    .toBe(0);
  // Its kept name goes with its state file (the run's own data).
  rmSync(resolve(run, "far", `${FAR.device}.state.toml`), { force: true });
  for (const device of names) await page.request.post("/api/forget", { data: { device } });
}

async function startBridge(page: Page) {
  expect((await page.request.post("/api/far", { data: { sender: FAR.sender, action: "start" } })).status()).toBe(200);
  await expect
    .poll(async () => (await api(page).devices()).devices.map((d: any) => d.name), { timeout: 60_000, intervals: [2_000] })
    .toContain(FAR.device);
}

test("a far sender renames its bridge, re-routes only the receivers it confirmed, and the bridge keeps the name", async ({ page }) => {
  test.setTimeout(300_000);
  const msgs = watch(page);
  page.on("dialog", (d) => d.accept());
  const a = api(page);
  try {
    await startBridge(page);
    expect((await (await a.subscribe(FAR.device)).json()).ok).toBe(true);
    await expect.poll(a.source, { timeout: 15_000 }).toBe(`L@${FAR.device}`);

    // "Rename and re-route": the plan lists the receiver on the old name,
    // the bridge renames itself and its host re-routes exactly that one.
    const out = await send(20, "rename", NEW, "reroute");
    const plan = answer(out, "plan");
    expect(plan).toEqual({ ok: true, name: FAR.device, receivers: [RECEIVER], reason: null });
    const renamed = answer(out, "renamed");
    expect(renamed).toEqual({ ok: true, name: NEW, rerouted: [RECEIVER], reason: null });
    expect(out).toContain(`dante name: ${NEW}\n`);
    await expect.poll(a.source, { timeout: 15_000 }).toBe(`L@${NEW}`);
    // Logged as the bridge's sender: the subscription and the run.
    const logged = (await a.changes()).filter((e: any) => e.user === `far:${FAR.sender}`);
    expect(logged.find((e: any) => e.kind === "subscription" && e.rx_device === DEVICE && e.rx_channel === RX))
      .toMatchObject({ ok: true, requested: { channel: "L", device: NEW } });
    expect(logged.find((e: any) => e.kind === "rename" && e.what === "reroute"))
      .toMatchObject({ ok: true, rx_device: NEW, name_before: FAR.device, name_after: NEW });

    // The page names the bridge by its new name, and Changes says who.
    await page.goto("/");
    await nav(page, "network");
    const row = page.locator(`[data-testid="far-row"][data-sender="${FAR.sender}"]`);
    await expect(row.getByTestId("dev-link")).toHaveText(NEW, { timeout: 15_000 });
    await nav(page, "changes");
    const entry = page.getByTestId("change-row").filter({ hasText: `re-route the receivers of ${FAR.device} to device ${NEW}` });
    await expect(entry.first()).toContainText(`far:${FAR.sender}`);

    // Restarted from the page: it comes back under the name it keeps.
    await nav(page, "network");
    await row.getByTestId("far-restart").click();
    await expect(page.getByTestId("far-note")).toHaveText(`${NEW}: restarted`);
    await expect.poll(async () => (await a.far()).running, { timeout: 15_000 }).toBe(true);
    expect((await a.far()).device).toBe(NEW);
    await expect
      .poll(async () => (await a.devices()).devices.map((d: any) => d.name), { timeout: 60_000, intervals: [2_000] })
      .toContain(NEW);
    expect((await a.devices()).devices.map((d: any) => d.name)).not.toContain(FAR.device);

    // "Rename only": renamed, nothing re-routed (no confirmation).
    const only = await send(20, "rename", FAR.device);
    expect(answer(only, "renamed")).toEqual({ ok: true, name: FAR.device, rerouted: [], reason: null });
    await expect
      .poll(async () => (await a.devices()).devices.map((d: any) => d.name), { timeout: 60_000, intervals: [2_000] })
      .toContain(FAR.device);
    expect(await a.source()).toBe(`L@${NEW}`);
  } finally {
    await restore(page);
  }
  expect(msgs).toEqual([]);
});

test("a re-route refused by the server reads as refused, never as an unreachable host", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = watch(page);
  const a = api(page);
  try {
    await startBridge(page);
    expect((await (await a.subscribe(FAR.device)).json()).ok).toBe(true);
    await expect.poll(a.source, { timeout: 15_000 }).toBe(`L@${FAR.device}`);
    // "Rename and re-route", but the receiver is re-patched while the user
    // reads the plan: the server refuses the re-route (dstack v0.6.275,
    // `HostError::Refused`), and dtray hears why.
    const out = await sendWith(25, () => a.subscribe(null), "rename", NEW, "reroute", "after", "4");
    expect(answer(out, "plan")).toEqual({ ok: true, name: FAR.device, receivers: [RECEIVER], reason: null });
    const renamed = answer(out, "renamed");
    expect(renamed).toMatchObject({ ok: true, name: NEW, rerouted: [] });
    expect(renamed.reason).toContain("not re-routed");
    expect(renamed.reason).toContain(`the receivers on ${FAR.device} changed since the plan`);
    expect(renamed.reason).not.toContain("unreachable");
    // Nothing moved, and the refusal is logged as the bridge's sender.
    expect(await a.source()).toBeNull();
    const refused = (await a.changes()).find((e: any) => e.kind === "rename" && e.what === "reroute" && e.user === `far:${FAR.sender}` && !e.ok);
    expect(refused?.message).toContain("changed since the plan");
  } finally {
    await restore(page);
  }
  expect(msgs).toEqual([]);
});

test("a bridge whose host cannot reach its server says the host is unreachable", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs = watch(page);
  const a = api(page);
  // The bridge as systemd runs it, but its config's `bind` is a port no
  // server listens on: the host is down (dstack v0.6.275, HostError::Down).
  const config = resolve(run, "far-down.toml");
  const suite = readFileSync(resolve(run, "config.toml"), "utf8");
  expect(suite).toMatch(/^bind = "127\.0\.0\.1:\d+"$/m);
  writeFileSync(config, suite.replace(/^bind = "127\.0\.0\.1:\d+"$/m, 'bind = "127.0.0.1:9"'));
  await page.request.post("/api/far", { data: { sender: FAR.sender, action: "stop" } });
  const bridge = spawn(resolve(root, "target/debug/dcontroller"), ["far-bridge", config, FAR.sender], { stdio: "ignore" });
  const failed = new Promise<never>((_, fail) => bridge.once("error", fail));
  failed.catch(() => {});
  try {
    await Promise.race([new Promise((ok) => bridge.once("spawn", ok)), failed]);
    await expect
      .poll(async () => (await a.devices()).devices.map((d: any) => d.name), { timeout: 60_000, intervals: [2_000] })
      .toContain(FAR.device);
    const out = await send(20, "rename", NEW, "reroute");
    // The rename stays possible ("Rename only"), with no receivers and why.
    const plan = answer(out, "plan");
    expect(plan).toMatchObject({ ok: true, name: FAR.device, receivers: [] });
    expect(plan.reason).toMatch(/^the host is unreachable: the dcontroller server at http:\/\/127\.0\.0\.1:9: /);
    // Renamed; the re-route says the host is down, not that it refused.
    const renamed = answer(out, "renamed");
    expect(renamed).toMatchObject({ ok: true, name: NEW, rerouted: [] });
    expect(renamed.reason).toMatch(/^renamed; .*the host is unreachable: the dcontroller server at http:\/\/127\.0\.0\.1:9: /);
    expect(renamed.reason).not.toContain("not re-routed:");
  } finally {
    if (bridge.exitCode === null && bridge.signalCode === null && bridge.pid !== undefined) {
      const exited = new Promise((x) => bridge.once("exit", x));
      bridge.kill("SIGTERM");
      await exited;
    }
    rmSync(config, { force: true });
    await restore(page);
  }
  expect(msgs).toEqual([]);
});

test("a bridge renamed outside dcontroller is shown, and its receivers move only on the confirmed re-route", async ({ page }) => {
  test.setTimeout(300_000);
  const msgs = watch(page);
  const a = api(page);
  try {
    await startBridge(page);
    expect((await (await a.subscribe(FAR.device)).json()).ok).toBe(true);
    await expect.poll(a.source, { timeout: 15_000 }).toBe(`L@${FAR.device}`);
    // The server knows a device across a rename by its last record (its
    // clock id, else its MAC, on its ARC port; dstack's devices here have no
    // clock answer), written every 30 s (`known.rs`): its MAC read, then one
    // write period.
    await expect
      .poll(async () => (await a.devices()).devices.find((d: any) => d.name === FAR.device)?.network?.[0]?.mac ?? "", { timeout: 60_000 })
      .not.toBe("");
    await page.waitForTimeout(31_000);
    // A place on the Map and a scene that names the bridge (#217).
    expect((await page.request.post("/api/place", { data: { device: FAR.device, place: PLACE } })).status()).toBe(200);
    const post = async (path: string, data: object) => (await page.request.post(path, { data })).json();
    const draft = await post("/api/scenes/draft", { name: SCENE, devices: [DEVICE] });
    expect(draft.ok, draft.message).toBe(true);
    const saved = await post("/api/scenes/save", { name: SCENE, devices: [DEVICE], rows: draft.value.rows });
    expect(saved.ok, saved.message).toBe(true);
    expect(await a.sceneSource()).toBe(FAR.device);

    // Renamed straight over its ARC, as Dante Controller does.
    expect(execFileSync(ARC, [routed.ip, BRIDGE_ARC, "device", "0", OUTSIDE]).toString().trim()).toBe(OUTSIDE);
    await page.goto("/#map");
    const alarm = page.getByTestId("renamed-alarm");
    await expect(alarm).toHaveText(`${FAR.device} renamed to ${OUTSIDE}: 1 receiver lost its source`, { timeout: 120_000 });
    // Nothing moved by itself.
    expect(await a.source()).toBe(`L@${FAR.device}`);
    // Its place follows the new name at once (the known devices' next
    // write, every 30 s); the scene waits for the confirmed re-route.
    await expect.poll(async () => (await a.places())[OUTSIDE], { timeout: 45_000 }).toBe(PLACE);
    expect((await a.places())[FAR.device]).toBeUndefined();
    // Logged as what the device did (no user confirmed it), on the
    // Changes page too.
    expect((await a.changes()).find((e: any) => e.kind === "rename" && e.what === "follow" && e.rx_device === OUTSIDE))
      .toMatchObject({ ok: true, user: "device status", name_before: FAR.device });
    await nav(page, "changes");
    await expect(page.getByTestId("change-row").filter({ hasText: `place and history of ${FAR.device} follow its new name ${OUTSIDE}` }).first())
      .toBeVisible({ timeout: 15_000 });
    await page.goto("/#map");
    expect(await a.sceneSource()).toBe(FAR.device);

    await page.getByTestId("renamed-alarm-open").click();
    await expect(page).toHaveURL(new RegExp(`#map/device/${OUTSIDE}$`));
    const card = page.getByTestId("map-dev-renamed");
    await expect(card.locator(".alarm")).toHaveText(`${FAR.device} renamed to ${OUTSIDE}: 1 receiver lost its source`);
    await expect(card.locator(".alarm")).toHaveAttribute("title", `${RECEIVER} ← ${OUTSIDE} 1 · L`);
    // The renamed box stands in its place, not in "no place set". The
    // bridge runs on the test device's address, so the two are one machine
    // (#260), named by that address until someone names it: the bridge is a
    // row of it, and the machine stands in the bridge's place (it has none
    // of its own).
    await expect(page.locator(`[data-testid="machine-join"][data-part="${OUTSIDE}"]`)).toHaveAttribute("data-in", routed.ip);
    await expect(page.locator(`[data-testid="place-edit"][data-device="${routed.ip}"] [data-testid="place-input"]`)).toHaveValue(PLACE);

    // A dismissed confirm moves nothing.
    page.once("dialog", (d) => d.dismiss());
    await card.getByTestId("renamed-reroute").click();
    await page.waitForTimeout(1_000);
    expect(await a.source()).toBe(`L@${FAR.device}`);

    let asked = "";
    page.once("dialog", (d) => {
      asked = d.message();
      d.accept();
    });
    await card.getByTestId("renamed-reroute").click();
    await expect(page.getByTestId("renamed-note")).toHaveText(`Re-routed 1 receiver to ${OUTSIDE}`, { timeout: 30_000 });
    expect(asked).toBe(`Re-route 1 receiver from ${FAR.device} to ${OUTSIDE}?\n${RECEIVER} ← ${OUTSIDE} 1 · L`);
    await expect.poll(a.source, { timeout: 15_000 }).toBe(`L@${OUTSIDE}`);
    await expect(alarm).toHaveCount(0, { timeout: 15_000 });
    await expect(card).toHaveCount(0);
    expect((await a.devices()).renamed).toEqual([]);
    const run = (await a.changes()).find((e: any) => e.kind === "rename" && e.what === "reroute" && e.rx_device === OUTSIDE);
    expect(run).toMatchObject({ ok: true, user: "local", name_before: FAR.device, message: `re-routed 1 receiver(s) from ${FAR.device} to ${OUTSIDE}; scenes moved: ${SCENE}` });
    // The confirmed re-route moved the scene's row too.
    expect(await a.sceneSource()).toBe(OUTSIDE);

    // Put back: its name over ARC; the place follows it back.
    expect(execFileSync(ARC, [routed.ip, BRIDGE_ARC, "device", "0", FAR.device]).toString().trim()).toBe(FAR.device);
    await expect.poll(async () => (await a.places())[FAR.device], { timeout: 90_000 }).toBe(PLACE);
  } finally {
    await restore(page);
  }
  expect(msgs).toEqual([]);
});
