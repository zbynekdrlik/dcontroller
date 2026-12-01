import { test, expect, type ConsoleMessage } from "@playwright/test";
import { nav, root, run } from "../env";
import { spawn, type ChildProcess } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

// Two devices with one Dante name (#169): dstack's warning
// (`Discovery::same_names`, dstack#527) is an alarm on every page, a red
// line on the name's Map box and its card, and a log entry when it starts
// and when it ends. Two dstack devices run under one name on the
// namespace's third and fourth addresses (two device ids). dstack names
// them only after 30 s side by side, and clears 120 s after one stops.
const TWIN = "dc-e2e-twin";
const IPS = ["10.199.0.3", "10.199.0.4"];

function start(i: number): ChildProcess {
  const config = resolve(run, `twin-${i}.toml`);
  const state = resolve(run, `twin-${i}-state.toml`);
  rmSync(state, { force: true });
  writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/twin-device.toml"), "utf8") + `state_file = "${state}"\n`);
  return spawn(
    resolve(root, "target/debug/dstack-dev"),
    ["--config", config, "--ip", IPS[i], "--clock", "system", "--control", resolve(run, `twin-${i}-control.sock`)],
    { stdio: "ignore" },
  );
}

async function stop(c: ChildProcess) {
  if (c.exitCode !== null || c.signalCode !== null) return;
  const exited = new Promise((r) => c.once("exit", r));
  c.kill("SIGTERM");
  await exited;
}

test("two devices with one name are an alarm on every page, on the map and in the log, until one stops", async ({ page }) => {
  test.setTimeout(540_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const api = async () => page.request.get("/api/devices").then((r) => r.json());
  const twins = async () => (await api()).same_names.find((s: any) => s.name.toLowerCase() === TWIN) ?? null;
  const log = async () => (await page.request.get("/api/changes").then((r) => r.json())).filter((e: any) => e.kind === "status" && e.what === "same-name" && e.rx_device.toLowerCase() === TWIN);
  const since = Math.floor(Date.now() / 1000);

  // No duplicate yet: no alarm.
  const read = () => page.waitForResponse((r) => r.url().endsWith("/api/devices") && r.ok());
  const first = read();
  await page.goto("/#routing");
  await first;
  await read();
  await expect(page.getByTestId("same-name-alarm")).toHaveCount(0);
  expect((await api()).same_names).toEqual([]);

  const kids = [start(0), start(1)];
  try {
    // Named by dstack: both devices, each with its own address and id.
    await expect.poll(async () => (await twins())?.devices?.length ?? 0, { timeout: 240_000, intervals: [3_000] }).toBe(2);
    const s = await twins();
    expect(s.devices.flatMap((d: any) => d.addresses).sort()).toEqual(IPS);
    expect(new Set(s.devices.map((d: any) => d.device_id)).size).toBe(2);

    // An alarm on this page and on another, naming the name and both
    // addresses, with what dcontroller cannot see.
    const alarm = page.getByTestId("same-name-alarm");
    await expect(alarm).toContainText(`“${TWIN}`, { timeout: 15_000 });
    await expect(alarm).toHaveAttribute("role", "alert");
    for (const ip of IPS) await expect(alarm).toContainText(ip);
    await expect(alarm).toContainText("2 devices");
    await expect(page.getByTestId("same-name-blind")).toContainText("another subnet or VLAN");
    await expect(page.getByTestId("same-name-blind")).toContainText("5353");
    await nav(page, "clock");
    await expect(alarm).toBeVisible();

    // The name's Map box and its card say it.
    await page.setViewportSize({ width: 1600, height: 900 });
    await page.goto("/#map");
    const box = page.getByTestId("map").locator(`[data-testid="map-node"][data-node="${TWIN}" i]`);
    await expect(box.getByTestId("map-node-same-name")).toHaveText("same name: 2 devices", { timeout: 30_000 });
    await page.goto(`/#map/device/${TWIN}`);
    const card = page.getByTestId("map-dev-same-name");
    await expect(card).toContainText("Same name:", { timeout: 15_000 });
    for (const ip of IPS) await expect(card).toContainText(ip);

    // Logged once when it started.
    const started = (await log()).filter((e: any) => !e.ok && e.at >= since);
    expect(started.length).toBe(1);
    expect(started[0].user).toBe("discovery");
    for (const ip of IPS) expect(started[0].rx_label).toContain(ip);
    await page.goto("/#changes");
    await expect(page.getByTestId("changes-table").getByText(`same name ${TWIN}`, { exact: false }).first()).toBeVisible({ timeout: 15_000 });

    // One stops: the warning clears (120 s after its last answer), and
    // that is logged too.
    await stop(kids[1]);
    await expect.poll(twins, { timeout: 240_000, intervals: [5_000] }).toBeNull();
    await expect(alarm).toHaveCount(0, { timeout: 15_000 });
    const ended = (await log()).filter((e: any) => e.ok && e.at >= since);
    expect(ended.length).toBe(1);
    expect(ended[0].message).toContain(`only one device answers as`);
  } finally {
    for (const k of kids) await stop(k);
    // Off the list, then forgotten, so later specs see no extra box.
    await expect
      .poll(async () => (await api()).devices.some((d: any) => d.name.toLowerCase() === TWIN), { timeout: 120_000, intervals: [2_000] })
      .toBe(false);
    await page.request.post("/api/forget", { data: { device: TWIN } });
  }
  expect(msgs).toEqual([]);
});
