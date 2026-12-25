import { test, expect, type ConsoleMessage } from "@playwright/test";
import { DSYNC, nav } from "../env";

// A dsync clock that lost its lock is an alarm on every page (#124 phase 2).
// The stand-in service node `DSYNC.up` (global-setup.ts) is told to lose its
// lock and to get it back; a node that does not answer (`DSYNC.down`) and one
// on a newer schema (`DSYNC.newer`) are no lost lock and raise none.
const lock = (locked: boolean) => fetch(`http://${DSYNC.up}/lock?locked=${locked ? 1 : 0}`).then((r) => r.json());

test("a dsync clock that lost its lock is an alarm on every page, gone once it locks again", async ({ page }) => {
  // The alarm waits a minute: a clock that locks again by itself is none (#345).
  test.setTimeout(240_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  const up = async () =>
    (await (await page.request.get("/api/clocks")).json()).services.find((s: { node: string }) => s.node === DSYNC.up);
  await expect.poll(async () => (await up())?.ptp_phase_locked, { timeout: 30_000 }).toBe(true);
  // Locked, with the other stand-ins silent or newer: no alarm, once the
  // page has read the clocks (twice, so the first read is drawn).
  const read = () => page.waitForResponse((r) => r.url().endsWith("/api/clocks") && r.ok());
  const first = read();
  await page.goto("/#routing");
  await first;
  await read();
  await expect(page.getByTestId("dsync-alarm")).toHaveCount(0);
  try {
    expect(await lock(false)).toEqual({ ok: true });
    await expect.poll(async () => (await up())?.ptp_phase_locked, { timeout: 30_000 }).toBe(false);
    // On a page that is not the Clock page; not before it lasted a minute.
    const alarm = page.getByTestId("dsync-alarm");
    const since = Date.now() - (await up()).unwell_ms;
    await read();
    await expect(alarm).toHaveCount(0);
    await expect(alarm).toHaveText(`dsync clock lost its lock: ${DSYNC.up} (PTP not locked (mode ACQ))`, { timeout: 90_000 });
    expect(Date.now() - since).toBeGreaterThanOrEqual(59_000);
    await expect(alarm).toHaveAttribute("role", "alert");
    await nav(page, "meters");
    await expect(alarm).toBeVisible();
    // The Map says it in its strip, once.
    await nav(page, "map");
    const clock = page.getByTestId("map-tiles-top").getByTestId("tile-clock");
    await expect(clock).toHaveClass(/\bbad\b/, { timeout: 30_000 });
    await expect(clock).toContainText(`dsync not locked: `);
    await expect(clock).toContainText(DSYNC.up);
    await expect(alarm).toHaveCount(0);
    await nav(page, "meters");
    // Its link opens the Clock page, where the node is on top.
    await alarm.getByRole("link").click();
    await expect(page).toHaveURL(/#clock$/);
    await expect(page.getByTestId("dsync-service").first()).toHaveAttribute("data-name", DSYNC.up, { timeout: 15_000 });
  } finally {
    await lock(true);
  }
  await expect.poll(async () => (await up())?.ptp_phase_locked, { timeout: 30_000 }).toBe(true);
  await expect(page.getByTestId("dsync-alarm")).toHaveCount(0, { timeout: 15_000 });
  expect(msgs).toEqual([]);
});

// A PC that runs without its dsync refuses the ask at once (#259, trial of
// 25.12.2026: cam5's stood two minutes and nothing said so), unlike one that
// is silent (`DSYNC.down`).
const run = (on: boolean) => fetch(`http://${DSYNC.up}/run?node=${DSYNC.old}&on=${on ? 1 : 0}`).then((r) => r.json());

test("a dsync that does not run on a PC that runs is an alarm on every page, gone once it runs", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const alarm = page.getByTestId("dsync-alarm");
  await page.goto("/#routing");
  try {
    await run(false);
    await expect(alarm).toHaveText(`dsync clock lost its lock: ${DSYNC.old} (dsync does not run)`, { timeout: 120_000 });
    await nav(page, "map");
    const clock = page.getByTestId("map-tiles-top").getByTestId("tile-clock");
    await expect(clock).toContainText(`dsync not running: ${DSYNC.old}`, { timeout: 30_000 });
    await nav(page, "clock");
    const node = page.locator(`[data-testid="dsync-service"][data-name="${DSYNC.old}"]`);
    await expect(node).toHaveAttribute("data-state", "bad");
    await expect(node.getByTestId("dsync-service-state")).toHaveText("dsync does not run");
  } finally {
    await run(true);
  }
  await expect(page.locator(`[data-testid="dsync-service"][data-name="${DSYNC.old}"]`)).toHaveAttribute("data-state", "ok", {
    timeout: 30_000,
  });
  await expect(alarm).toHaveCount(0, { timeout: 15_000 });
  expect(msgs).toEqual([]);
});
