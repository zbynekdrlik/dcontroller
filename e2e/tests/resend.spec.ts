import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { spawn } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { nav, root, run } from "../env";

// Resend on the Map line (#219, dstack #524, mockup v2): a dstack receiver
// of the `normal` profile (its endpoint asks) listens to the test device;
// its line's one action switches its link on and off, confirmed and
// logged, and the test device's own line (a `low_latency` receiver) shows
// the device's refusal at the button. The namespace loses no packet, so
// the line's counts (label, tiles, chart bars) come from the server's real
// answers passed on with numbers changed (`page.route`).
const DEVICE = "dc-e2e-device";
const RESEND = "dc-e2e-resend";
const LINE = `#map/link/${DEVICE}/${RESEND}`;
const SELF = `#map/link/${DEVICE}/${DEVICE}`;

function watch(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

test("a resend link is switched on and off only on a confirmed click, logged, and a refusal shows at the button", async ({ page }) => {
  test.setTimeout(300_000);
  const msgs = watch(page);
  const json = async (path: string) => (await page.request.get(path)).json();
  const line = async () => ((await json("/api/links")).resend as any[]).find((l) => l.from === DEVICE && l.to === RESEND) ?? null;
  const answers = async () => ((await json("/api/links")).resend_devices as any[]).map((d) => `${d.device} ${d.ability}`);
  // The resend entries, the newest first (as the log lists them).
  const logged = async () => ((await json("/api/changes")) as any[]).filter((e) => e.kind === "resend");
  const config = resolve(run, "resend-device.toml");
  const state = resolve(run, "resend-state.toml");
  rmSync(state, { force: true });
  writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/resend-device.toml"), "utf8") + `state_file = "${state}"\n`);
  const child = spawn(
    resolve(root, "target/debug/dstack-dev"),
    ["--config", config, "--ip", "10.199.0.3", "--clock", "system", "--control", resolve(run, "resend-control.sock")],
    { stdio: "ignore" },
  );
  // A dstack-dev that cannot start fails the test, never hangs it.
  const spawnError = new Promise<never>((_, fail) => child.once("error", fail));
  spawnError.catch(() => {});
  const listed = async () => ((await json("/api/devices")).devices as any[]).some((d) => d.name === RESEND);
  try {
    await Promise.race([new Promise((ok) => child.once("spawn", ok)), spawnError]);
    await expect.poll(async () => ((await json("/api/devices")).devices as any[]).find((d) => d.name === RESEND)?.channels?.rx?.length ?? 0, { timeout: 60_000 }).toBe(2);
    const sub = await page.request.post("/api/subscription", {
      data: { rx_device: RESEND, rx_channel: 1, source: { channel: "Mix L", device: DEVICE } },
    });
    expect((await sub.json()).ok).toBe(true);
    // Both receivers answer their resend state (dstack v0.6.271), each
    // with its ability; the link is off by default.
    await expect.poll(answers, { timeout: 30_000 }).toEqual(expect.arrayContaining([`${RESEND} asks`, `${DEVICE} low_latency`]));
    expect((await line())?.on ?? false).toBe(false);
    const before = (await logged()).length;

    await page.goto(`/${LINE}`);
    const button = page.getByTestId("map-resend");
    await expect(button).toHaveText("Resend: off", { timeout: 30_000 });
    await expect(button).toHaveAttribute("aria-pressed", "false");
    await expect(page.getByTestId("map-title")).toHaveText(`${DEVICE} → ${RESEND}`);

    // A dismissed confirm sends nothing.
    page.once("dialog", (d) => d.dismiss());
    await button.click();
    await page.waitForTimeout(1_000);
    expect((await logged()).length).toBe(before);
    expect((await line())?.on ?? false).toBe(false);

    // Switched on: the question names the line; the state read again.
    let asked = "";
    page.once("dialog", (d) => {
      asked = d.message();
      d.accept();
    });
    await button.click();
    await expect(page.getByTestId("map-resend-note")).toHaveText("Resend on", { timeout: 15_000 });
    expect(asked).toBe(`Switch resend on: ${RESEND} ← ${DEVICE}?\nLost packets from ${DEVICE} are asked again.`);
    await expect(button).toHaveText("Resend: on", { timeout: 15_000 });
    await expect(button).toHaveAttribute("aria-pressed", "true");
    expect((await line()).on).toBe(true);
    await expect(page.getByTestId("map-state")).toContainText("resend on", { timeout: 15_000 });
    // The line says it next to its latency.
    const hash = await page.evaluate(() => location.hash);
    await expect(page.locator(`[data-testid="map-label"][data-edge="${hash}"]`)).toContainText("↻ 0", { timeout: 15_000 });
    const on = (await logged())[0];
    expect(on).toMatchObject({ user: "local", rx_device: RESEND, rx_label: DEVICE, name_before: "off", name_asked: "on", name_after: "on", ok: true, message: "switched on" });

    // The figures a lossy network would bring (the server's own answers,
    // numbers changed): the label, two tiles, the chart's bars.
    await expect.poll(async () => (await json(`/api/history/${RESEND}`)).flows.length, { timeout: 40_000 }).toBeGreaterThan(0);
    await page.route("**/api/links", async (route) => {
      const response = await route.fetch();
      const body = await response.json();
      for (const l of body.resend) {
        if (l.from === DEVICE && l.to === RESEND) {
          l.recovered = [20, 1280, 1280, 1280];
          l.missing = [0, 4, 4, 4];
        }
      }
      await route.fulfill({ response, json: body });
    });
    await page.route(`**/api/history/${RESEND}*`, async (route) => {
      const response = await route.fetch();
      const body = await response.json();
      const n = body.t.length;
      const rec = Array(n).fill(0);
      const miss = Array(n).fill(0);
      rec[n - 3] = 1000;
      rec[n - 2] = 280;
      miss[n - 2] = 4;
      body.resend = [{ source: DEVICE, recovered: rec, missing: miss }];
      await route.fulfill({ response, json: body });
    });
    await page.reload();
    await expect(page.getByTestId("map-recovered").locator(".v")).toHaveText("1 280", { timeout: 30_000 });
    await expect(page.getByTestId("map-missing").locator(".v")).toHaveText("4");
    await expect(page.getByTestId("map-missing")).toHaveClass(/bad/);
    await expect(page.getByTestId("map-state")).toContainText("4 still missing in the last hour");
    await expect(page.getByTestId("map-state")).toHaveClass(/bad/);
    await expect(page.locator(`[data-testid="map-label"][data-edge="${hash}"]`)).toContainText("↻ 1 280 · 4 missing", { timeout: 15_000 });
    await expect(page.getByTestId("map-chart")).toHaveAttribute("data-resend-marks", "2", { timeout: 15_000 });
    await expect(page.getByTestId("map-chart")).toHaveAttribute("data-resend-most", "1000");
    await page.unrouteAll({ behavior: "wait" });

    // Switched off again, the same way.
    await page.reload();
    await expect(button).toHaveText("Resend: on", { timeout: 30_000 });
    page.once("dialog", (d) => {
      asked = d.message();
      d.accept();
    });
    await button.click();
    await expect(page.getByTestId("map-resend-note")).toHaveText("Resend off", { timeout: 15_000 });
    expect(asked).toBe(`Switch resend off: ${RESEND} ← ${DEVICE}?\nLost packets from ${DEVICE} are no longer asked again.`);
    await expect(button).toHaveText("Resend: off", { timeout: 15_000 });
    expect((await line())?.on ?? false).toBe(false);
    expect((await logged())[0]).toMatchObject({ name_before: "on", name_asked: "off", name_after: "off", ok: true, message: "switched off" });

    // The test device is `low_latency`: its own line's switch is refused
    // by the device, and the reason stays at the button.
    await page.goto(`/${SELF}`);
    await expect(button).toHaveText("Resend: off", { timeout: 30_000 });
    page.once("dialog", (d) => d.accept());
    await button.click();
    await expect(page.getByTestId("map-resend-note")).toHaveText(/^refused: low_latency/, { timeout: 15_000 });
    await expect(page.getByTestId("map-resend-note")).toHaveClass(/bad/);
    await expect(button).toHaveText("Resend: off");
    expect((await logged())[0]).toMatchObject({ rx_device: DEVICE, rx_label: DEVICE, name_asked: "on", name_after: "off", ok: false });

    // Changes names each switch.
    await nav(page, "changes");
    await expect(page.locator('[data-testid="change-row"][data-kind="resend"]').first()).toContainText(`resend @ ${DEVICE} ← ${DEVICE}`, { timeout: 15_000 });
    await expect(page.locator('[data-testid="change-row"][data-kind="resend"]').filter({ hasText: `resend @ ${RESEND} ← ${DEVICE}` })).toHaveCount(2);
  } finally {
    // Off whatever happened above, then the device goes.
    await page.request.post("/api/resend", { data: { receiver: RESEND, source: DEVICE, on: false } }).catch(() => {});
    await page.request.post("/api/subscription", { data: { rx_device: RESEND, rx_channel: 1, source: null } }).catch(() => {});
    if (child.exitCode === null && child.pid !== undefined) {
      const exited = new Promise((x) => child.once("exit", x));
      child.kill("SIGTERM");
      await Promise.race([exited, spawnError]);
    }
    await expect.poll(listed, { timeout: 90_000, intervals: [2_000] }).toBe(false);
    await page.request.post("/api/forget", { data: { device: RESEND } });
  }
  expect(msgs).toEqual([]);
});
