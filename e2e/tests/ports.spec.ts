import { test, expect, type ConsoleMessage } from "@playwright/test";
import { spawn } from "node:child_process";
import { openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { nav, root, run } from "../env";

// A device's port mode (#268, dstack v0.6.294, v0.6.297): its panel's `what`
// line says "Ports: redundant", "Set ports…" (confirmed, naming the device
// and the mode) sets the other one, the line then says "after reboot:
// switched · reboot needed", and the existing Reboot runs it: the server
// follows the device's return and the panel reads "Ports: switched" back.
// Switched, the device lists its primary alone (as the TEAC does) and still
// offers the choice: the same way back to redundant. Each is in Changes.
// dstack's own device offers none (its board info lacks the switch
// redundancy bit), so the device here is `examples/ports_device`: a real
// dstack device whose info port is held by the example, which sets that
// bit in its board info, reports the mode word in its network info (a
// second interface while redundant), takes the port-mode write and goes
// silent for a few seconds on the reboot.
const PORTS = "dc-e2e-ports";
const DEVICE = "dc-e2e-device";

test("a device's preferred leader and port mode show in its panel; Set ports… sets the other, Reboot runs it, read back; each in Changes", async ({ page }) => {
  test.setTimeout(300_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const json = async (path: string) => (await page.request.get(path)).json();
  const devices = async () => (await json("/api/devices")).devices as any[];
  const device = async () => (await devices()).find((d) => d.name === PORTS);
  const logged = async () => ((await json("/api/changes")) as any[]).filter((e) => e.kind === "addressing" && e.rx_device === PORTS);
  const posts: string[] = [];
  page.on("request", (r) => {
    const path = new URL(r.url()).pathname;
    if (path === "/api/ports" || path === "/api/reboot") posts.push(`${path} ${r.postData()}`);
  });

  const config = resolve(run, "ports-device.toml");
  const state = resolve(run, "ports-state.toml");
  rmSync(state, { force: true });
  writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/ports-device.toml"), "utf8") + `state_file = "${state}"\n`);
  const out = openSync(resolve(run, "ports-device.log"), "w");
  const child = spawn(resolve(root, "target/debug/examples/ports_device"), [config, "10.199.0.3", resolve(run, "ports.sock")], {
    stdio: ["ignore", out, out],
  });
  // A device that cannot start fails the test, never hangs it.
  const spawnError = new Promise<never>((_, fail) => child.once("error", fail));
  spawnError.catch(() => {});
  const listed = async () => (await devices()).some((d) => d.name === PORTS);
  try {
    await Promise.race([new Promise((ok) => child.once("spawn", ok)), spawnError]);
    // Read with its network info: two interfaces, redundant now and after
    // the next reboot. The test device offers none.
    await expect
      .poll(async () => (await device())?.port_mode ?? null, { timeout: 90_000 })
      .toEqual({ current: "redundant", configured: "redundant", reboot_needed: false });
    expect((await device()).network.length).toBe(2);
    await expect
      .poll(async () => (await devices()).find((d) => d.name === DEVICE)?.network?.length ?? 0, { timeout: 60_000 })
      .toBe(1);
    expect((await devices()).find((d) => d.name === DEVICE).port_mode).toBeNull();

    await page.goto(`/#map/device/${PORTS}`);
    const what = page.getByTestId("map-what");
    await expect(what).toContainText("Ports: redundant", { timeout: 30_000 });
    await expect(what).not.toContainText("after reboot");
    await expect(what).not.toContainText("reboot needed");
    await expect(page.getByTestId("map-reboot")).toHaveCount(0);
    const set = page.getByTestId("map-set-ports");
    await expect(set).toHaveText("Set ports…");
    await expect(set).toHaveAttribute("data-value", "switched");

    // Its preferred leader setting (#334): none on the test device; here
    // off, set on after a confirm that says what it can do, read back.
    await expect.poll(async () => (await device())?.clock?.preferred ?? null, { timeout: 90_000 }).toBe(false);
    const leader = page.getByTestId("map-set-leader");
    await expect(leader).toHaveText("Preferred leader on…", { timeout: 30_000 });
    await expect(what).not.toContainText("preferred leader");
    page.once("dialog", (d) => d.dismiss());
    await leader.click();
    await expect(leader).toBeEnabled();
    for (const on of ["on", "off"]) {
      let asked = "";
      page.once("dialog", (d) => {
        asked = d.message();
        d.accept();
      });
      await leader.click();
      await expect(page.getByTestId("map-leader-note")).toHaveText(`set: preferred leader ${on}`, { timeout: 15_000 });
      expect(asked).toMatch(new RegExp(`^Set preferred leader of ${PORTS} ${on}\\?\\nThe clock may move`));
      await expect(leader).toHaveText(`Preferred leader ${on === "on" ? "off" : "on"}…`, { timeout: 30_000 });
      if (on === "on") await expect(what).toContainText("preferred leader");
      else await expect(what).not.toContainText("preferred leader");
      expect((await device()).clock.preferred).toBe(on === "on");
      const entry = (await logged()).find((e) => e.what === "leader");
      expect(entry).toMatchObject({ user: "local", ok: true, name_asked: `preferred leader ${on}` });
      expect(entry.name_before).toMatch(new RegExp(`^preferred leader ${on === "on" ? "off" : "on"}, follows, grandmaster `));
      expect(entry.name_after).toMatch(new RegExp(`^preferred leader ${on}, follows, grandmaster `));
    }
    expect((await devices()).find((d) => d.name === DEVICE).clock?.preferred ?? null).toBeNull();
    expect(readFileSync(resolve(run, "ports-device.log"), "utf8").match(/preferred-leader write from/g)?.length).toBe(2);

    // A dismissed confirm sends nothing.
    page.once("dialog", (d) => d.dismiss());
    await set.click();
    await expect(set).toBeEnabled();
    expect(posts).toEqual([]);

    // Confirmed: the question names the device, the mode and the reboot;
    // the device takes it, the line says what waits.
    let question = "";
    page.once("dialog", (d) => {
      question = d.message();
      d.accept();
    });
    await set.click();
    await expect(page.getByTestId("map-ports-note")).toHaveText("set: ports switched; it takes effect at the device's reboot", {
      timeout: 15_000,
    });
    expect(question).toBe(`Set ports of ${PORTS} to switched?\nThe device must reboot to run it.`);
    expect(posts).toEqual([`/api/ports {"device":"${PORTS}","mode":"switched"}`]);
    await expect(what).toContainText("Ports: redundant · after reboot: switched · reboot needed", { timeout: 15_000 });
    await expect(set).toHaveAttribute("data-value", "redundant");
    expect((await device()).port_mode).toEqual({ current: "redundant", configured: "switched", reboot_needed: true });
    const setEntry = (await logged()).find((e) => e.what === "ports");
    expect(setEntry).toMatchObject({ user: "local", ok: true, name_asked: "ports switched" });
    expect(setEntry.name_before).toMatch(/; ports redundant$/);
    expect(setEntry.name_after).toMatch(/; ports redundant \(next reboot: switched\)$/);

    // Reboot: its question names the mode; the device goes silent (the
    // server's answer), then comes back running it.
    const reboot = page.getByTestId("map-reboot");
    await expect(reboot).toBeVisible();
    let rebootQuestion = "";
    page.once("dialog", (d) => {
      rebootQuestion = d.message();
      d.accept();
    });
    const answered = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/reboot", { timeout: 40_000 });
    await reboot.click();
    expect(await (await answered).json()).toMatchObject({
      ok: true,
      message: "done, the device went silent: it restarts, its audio stops until it is back",
    });
    expect(rebootQuestion).toBe(`Reboot ${PORTS}?\nIt applies: ports switched.\nIts audio stops until it is back.`);
    expect(posts.slice(1)).toEqual([`/api/reboot {"device":"${PORTS}"}`]);
    await expect
      .poll(async () => (await logged()).find((e) => e.what === "back")?.ok ?? null, { timeout: 60_000 })
      .toBe(true);
    const back = (await logged()).find((e) => e.what === "back");
    expect(back.name_after).toMatch(/; ports switched$/);
    expect((await logged()).find((e) => e.what === "reboot")).toMatchObject({ user: "local", ok: true, name_asked: "ports switched" });

    // Read back: switched, nothing waits.
    await expect(what).toContainText("Ports: switched", { timeout: 60_000 });
    await expect(what).not.toContainText("after reboot");
    await expect(what).not.toContainText("reboot needed");
    await expect(page.getByTestId("map-reboot")).toHaveCount(0);
    await expect(set).toHaveAttribute("data-value", "redundant");
    expect((await device()).port_mode).toEqual({ current: "switched", configured: "switched", reboot_needed: false });
    // The port-mode write went to the device once: no write when asked
    // again for what it is configured to (unit-tested), none here.
    expect(readFileSync(resolve(run, "ports-device.log"), "utf8").match(/port-mode write from/g)?.length).toBe(1);

    // Switched, it lists its primary alone and still offers the choice:
    // back to redundant the same way (dstack v0.6.297: the board info says
    // it, never the interface count).
    expect((await device()).network.length).toBe(1);
    question = "";
    page.once("dialog", (d) => {
      question = d.message();
      d.accept();
    });
    await set.click();
    await expect(page.getByTestId("map-ports-note")).toHaveText("set: ports redundant; it takes effect at the device's reboot", {
      timeout: 15_000,
    });
    expect(question).toBe(`Set ports of ${PORTS} to redundant?\nThe device must reboot to run it.`);
    await expect(what).toContainText("Ports: switched · after reboot: redundant · reboot needed", { timeout: 15_000 });
    await expect(set).toHaveAttribute("data-value", "switched");
    rebootQuestion = "";
    page.once("dialog", (d) => {
      rebootQuestion = d.message();
      d.accept();
    });
    const answeredBack = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/reboot", { timeout: 40_000 });
    await expect(reboot).toBeVisible();
    await reboot.click();
    expect(await (await answeredBack).json()).toMatchObject({ ok: true });
    expect(rebootQuestion).toBe(`Reboot ${PORTS}?\nIt applies: ports redundant.\nIts audio stops until it is back.`);
    await expect
      .poll(async () => (await logged()).filter((e) => e.what === "back" && e.ok).length, { timeout: 60_000 })
      .toBe(2);
    expect((await logged()).find((e) => e.what === "back").name_after).toMatch(/; ports redundant$/);
    // Changes lists the newest first: this set and this reboot.
    const backSet = (await logged()).find((e) => e.what === "ports");
    expect(backSet).toMatchObject({ user: "local", ok: true, name_asked: "ports redundant" });
    expect(backSet.name_before).toMatch(/; ports switched$/);
    expect(backSet.name_after).toMatch(/; ports switched \(next reboot: redundant\)$/);
    expect((await logged()).find((e) => e.what === "reboot")).toMatchObject({ user: "local", ok: true, name_asked: "ports redundant" });
    await expect(what).toContainText("Ports: redundant", { timeout: 60_000 });
    await expect(what).not.toContainText("reboot needed");
    await expect(set).toHaveAttribute("data-value", "switched");
    expect((await device()).port_mode).toEqual({ current: "redundant", configured: "redundant", reboot_needed: false });
    expect((await device()).network.length).toBe(2);
    expect(readFileSync(resolve(run, "ports-device.log"), "utf8").match(/port-mode write from/g)?.length).toBe(2);

    // Changes names each.
    await nav(page, "changes");
    const rows = page.locator('[data-testid="change-row"][data-kind="addressing"]');
    await expect(rows.filter({ hasText: `set ports @ ${PORTS}` }).first()).toBeVisible({ timeout: 15_000 });
    await expect(rows.filter({ hasText: `set preferred leader @ ${PORTS}` }).first()).toBeVisible();
    await expect(rows.filter({ hasText: `back after the reboot @ ${PORTS}` }).first()).toBeVisible();
  } finally {
    if (child.exitCode === null && child.pid !== undefined) {
      const exited = new Promise((x) => child.once("exit", x));
      child.kill("SIGTERM");
      await Promise.race([exited, spawnError]);
    }
    await expect.poll(listed, { timeout: 90_000, intervals: [2_000] }).toBe(false);
    await page.request.post("/api/forget", { data: { device: PORTS } });
  }
  expect(msgs).toEqual([]);
});
