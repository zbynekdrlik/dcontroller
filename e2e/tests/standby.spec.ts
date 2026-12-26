import { test, expect, type ConsoleMessage } from "@playwright/test";
import { spawn, type ChildProcess } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { INTERCOM, STANDBY, nav, root, run } from "../env";

// A scene's way back by itself (#375, `[standby]` in the suite's config):
// the source of the scene switched to dies without a goodbye, as a program
// that crashes, and the box switches to the other scene without a person.
const DEVICE = "dc-e2e-device";
const RX = "dc-e2e-standby-rx";
const MIXER = "dc-e2e-standby-mixer";

type Rx = { channel: number; source: { channel: string; device: string } | null; state: string | null };
type Dev = { name: string; channels?: { rx: Rx[] } };
type Last = { name: string; user: string; at: number; standby: { back: string; source: string; after_s: number; heard: boolean; cannot: string } | null };

test("the box goes back by itself when the scene's source dies, and says so until a person switches", async ({ page }) => {
  test.setTimeout(420_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const get = async (path: string) => (await page.request.get(`/api${path}`)).json();
  const post = (path: string, data: unknown) => page.request.post(`/api${path}`, { data });
  const rx = async () => ((await get("/devices")).devices as Dev[]).find((d) => d.name === RX)?.channels?.rx ?? [];
  const last = async (): Promise<Last> => get("/scenes/last");
  const start = (name: string, ip: string): ChildProcess => {
    const [config, state] = [resolve(run, `${name}.toml`), resolve(run, `${name}.state.toml`)];
    rmSync(state, { force: true });
    writeFileSync(config, `name = "${name}"\n${readFileSync(resolve(root, "e2e/fixtures/standby-device.toml"), "utf8")}state_file = "${state}"\n`);
    return spawn(
      resolve(root, "target/debug/dstack-dev"),
      ["--config", config, "--ip", ip, "--clock", "system", "--control", resolve(run, `${name.slice(-5)}.sock`)],
      { stdio: "ignore" },
    );
  };
  const take = async (device: string, channels: string[]) => {
    for (const [i, channel] of channels.entries()) {
      const r = await (await post("/subscription", { rx_device: RX, rx_channel: i + 1, source: { channel, device } })).json();
      expect(r.ok, r.message).toBe(true);
    }
    await expect.poll(async () => (await rx()).map((r) => [r.source?.device, r.state]), { timeout: 60_000 }).toEqual(channels.map(() => [device, "connected"]));
  };
  const save = async (name: string) => {
    const draft = await (await post("/scenes/draft", { name, devices: [RX] })).json();
    const r = await (await post("/scenes/save", { name, devices: [RX], rows: draft.value.rows })).json();
    expect(r.ok, r.message).toBe(true);
  };
  const production = (on: 0 | 1) => fetch(`http://${INTERCOM.at}/_test/live?on=${on}`, { method: "POST" });

  const devices = [start(RX, "10.199.0.3"), start(MIXER, "10.199.0.4")];
  const mixer = devices[1];
  try {
    await expect.poll(async () => (await rx()).length, { timeout: 60_000 }).toBe(2);
    await expect.poll(async () => ((await get("/devices")).devices as Dev[]).some((d) => d.name === MIXER), { timeout: 60_000 }).toBe(true);
    await take(DEVICE, ["Mix L", "Mix R"]);
    await save(STANDBY.back);
    await take(MIXER, ["Out L", "Out R"]);
    await save(STANDBY.scene);

    // Switched to on the page, by a person: in force once it is heard. (The
    // receiver holds its rows already: a heartbeat is enough.)
    await page.goto("/#scenes");
    const row = page.locator(`[data-testid="scene-row"][data-name="${STANDBY.scene}"]`);
    await row.getByTestId("scene-preview").click();
    await page.getByTestId("scene-switch").click();
    await page.getByTestId("scene-confirm-ok").click();
    await expect(page.getByTestId("last-panel")).toContainText(`Last switch: ${STANDBY.scene}`, { timeout: 30_000 });
    // The receiver's flows are read once a minute.
    await expect.poll(async () => (await last()).standby, { timeout: 90_000 }).toEqual({ back: STANDBY.back, source: MIXER, after_s: 3, heard: true, cannot: "" });
    await page.getByTestId("last-check").click();
    const chip = page.getByTestId("last-standby");
    await expect(chip).toHaveText(`${STANDBY.back} by itself after 3 s without ${MIXER}`);
    await expect(chip).toHaveClass(/\bok\b/);
    await production(1);
    await expect.poll(async () => (await get("/alarms")).production, { timeout: 30_000 }).toBe("on");
    // It plays on: nothing goes by itself.
    await page.waitForTimeout(6_000);
    expect((await last()).name).toBe(STANDBY.scene);

    // The source dies.
    const killed = Date.now();
    mixer.kill("SIGKILL");
    await expect.poll(async () => (await last()).name, { timeout: 30_000, intervals: [250] }).toBe(STANDBY.back);
    const took = Date.now() - killed;
    expect(took, "never before three silent heartbeats").toBeGreaterThan(2_000);
    expect(took).toBeLessThan(10_000);
    expect((await last()).user).toBe("standby");
    await expect.poll(async () => (await rx()).map((r) => [r.source?.device, r.state]), { timeout: 60_000 }).toEqual([[DEVICE, "connected"], [DEVICE, "connected"]]);

    // Every page says so, and Changes has it with both rows.
    const alarm = async () => (await get("/alarms")).open.find((a: { key: string }) => a.key === "standby")?.words ?? null;
    await expect.poll(alarm, { timeout: 30_000 }).toMatch(new RegExp(`^"${STANDBY.scene}" fell silent: "${STANDBY.back}" since \\d\\d:\\d\\d by itself$`));
    await nav(page, "changes");
    await expect(page.getByTestId("alarms")).toContainText("by itself", { timeout: 15_000 });
    const log = (await get("/changes")).filter((e: { user: string }) => e.user === "standby");
    expect(log.map((e: { kind: string }) => e.kind).sort()).toEqual(["scene", "scene", "scene", "subscription", "subscription"]);

    // The source comes back: nobody goes there by itself.
    devices.push(start(MIXER, "10.199.0.4"));
    await page.waitForTimeout(12_000);
    expect((await last()).name).toBe(STANDBY.back);

    // A person switches (to where it is): the alarm is over.
    const same = await (await post("/scenes/preview", { name: STANDBY.back })).json();
    expect(same.changes).toBe(0);
    expect((await (await post("/scenes/apply", { name: STANDBY.back, at: "now", rows: [], settings: [] })).json()).ok).toBe(true);
    await expect.poll(alarm, { timeout: 30_000 }).toBeNull();
  } finally {
    await production(0);
    // Asked to end, they say goodbye; one that is killed stays listed until
    // its records run out, up to 2 min.
    for (const d of devices.filter((d) => d.exitCode === null && d.signalCode === null)) {
      const exited = new Promise((r) => d.once("exit", r));
      d.kill("SIGTERM");
      await exited;
    }
    for (const s of await get("/scenes")) await post("/scenes/delete", { name: s.name });
    for (const name of [RX, MIXER]) {
      await expect.poll(async () => ((await get("/devices")).devices as Dev[]).some((d) => d.name === name), { timeout: 120_000, intervals: [2_000] }).toBe(false);
      await post("/forget", { device: name });
    }
  }
  expect(msgs).toEqual([]);
});
