import { test, expect, type ConsoleMessage } from "@playwright/test";
import { spawn } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { nav, root, run } from "../env";

// The device global-setup.ts runs: dstack's own Dante device binary. It
// answers a meter subscription with a frame a second (silence: -126 dBFS).
const DEVICE = "dc-e2e-device";

test("the meters tab subscribes to the chosen device and shows its channel levels", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  await page.goto("/");
  await nav(page, "meters");
  const pick = page.locator(`[data-testid="mtr-device"][data-name="${DEVICE}"]`);
  await expect(pick).toBeVisible({ timeout: 30_000 });
  // No device chosen: every device's loudest channel each way (#123), not
  // an empty page.
  const allRow = page.locator(`[data-testid="mtr-all-row"][data-name="${DEVICE}"]`);
  await expect(allRow).toContainText("4 TX");
  await expect(allRow).toContainText("4 RX");
  await expect(allRow.locator('[data-testid="lvl"][data-dir="tx"]')).toHaveAttribute(
    "title",
    /^(1 · Mix L|2 · Mix R|3 · Talkback|4 · Click) < -60 dB$/,
    { timeout: 30_000 },
  );
  await expect(allRow.locator('[data-testid="lvl"][data-dir="rx"]')).toHaveCount(1);
  const devices = await page.evaluate(() => fetch("/api/devices").then((r) => r.json()));
  await expect(page.getByTestId("mtr-all-row")).toHaveCount(
    devices.devices.filter((d: { channels?: { tx: unknown[]; rx: unknown[] } }) => d.channels && d.channels.tx.length + d.channels.rx.length > 0).length,
  );
  await pick.click();
  await expect(page.getByTestId("mtr-all")).toHaveCount(0);
  await expect(page).toHaveURL(new RegExp(`#meters/${DEVICE}$`));
  await expect(pick).toHaveClass(/on/);

  // Frames come: every TX and RX channel with its label and level.
  await expect(page.getByTestId("mtr-head")).toHaveText(new RegExp(`^${DEVICE} · \\d+ frames · last \\d+ ms ago$`), {
    timeout: 15_000,
  });
  // The device's name is a link to its place on the Map (#123).
  await expect(page.getByTestId("mtr-head").getByTestId("dev-link")).toHaveAttribute("href", `#map/device/${DEVICE}`);
  const tx = page.getByTestId("mtr-tx").getByTestId("mtr-channel");
  const rx = page.getByTestId("mtr-rx").getByTestId("mtr-channel");
  await expect(tx).toHaveCount(4);
  await expect(rx).toHaveCount(4);
  await expect(tx.locator(".mlabel")).toHaveText(["1 · Mix L", "2 · Mix R", "3 · Talkback", "4 · Click"]);
  await expect(rx.locator(".mlabel")).toHaveText(["1 · Stage L", "2 · Stage R", "3 · Spare 3", "4 · Spare 4"]);
  // Silence reads below the bar's floor, the bar empty.
  await expect(tx.first().getByTestId("mtr-value")).toHaveText("< -60 dB");
  await expect(page.getByTestId("mtr-error")).toHaveCount(0);

  // The page shows what the server has, and frames keep coming.
  const a = await page.evaluate((d) => fetch(`/api/meters/${d}`).then((r) => r.json()), DEVICE);
  expect(a.tx.map((c: { label: string }) => c.label)).toEqual(["Mix L", "Mix R", "Talkback", "Click"]);
  expect(a.tx[0].dbfs).toBe(-126);
  await page.waitForTimeout(2500);
  const b = await page.evaluate((d) => fetch(`/api/meters/${d}`).then((r) => r.json()), DEVICE);
  expect(b.frames).toBeGreaterThan(a.frames);

  // The view stays in the URL with its device: a reload opens it again.
  await page.reload();
  await expect(page.locator(`[data-testid="mtr-device"][data-name="${DEVICE}"]`)).toHaveClass(/on/, { timeout: 30_000 });
  await expect(page.getByTestId("mtr-tx").getByTestId("mtr-channel")).toHaveCount(4, { timeout: 15_000 });
  // The hash is the address: moving it (back, a link) moves the view too.
  await page.evaluate(() => { location.hash = "#meters"; });
  await expect(page.getByTestId("mtr-all")).toBeVisible({ timeout: 15_000 });
  await page.goBack();
  await expect(page).toHaveURL(new RegExp(`#meters/${DEVICE}$`));
  await expect(page.getByTestId("mtr-tx").getByTestId("mtr-channel")).toHaveCount(4, { timeout: 15_000 });
  expect(msgs).toEqual([]);
});

// The first read of a device's meters starts its watch (#178): one GET on
// a device nobody watched gives its levels, not an empty report that looks
// like metering is down. A device of its own, so no earlier spec's watch
// is still running for it.
test("one meter read of a device nobody watched gives its levels", async ({ request }) => {
  test.setTimeout(240_000);
  const FRESH = "dc-e2e-fresh";
  const config = resolve(run, "fresh-device.toml");
  const state = resolve(run, "fresh-state.toml");
  rmSync(state, { force: true });
  writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/fresh-device.toml"), "utf8") + `state_file = "${state}"\n`);
  const child = spawn(
    resolve(root, "target/debug/dstack-dev"),
    ["--config", config, "--ip", "10.199.0.3", "--clock", "system", "--control", resolve(run, "fresh-control.sock")],
    { stdio: "ignore" },
  );
  // A dstack-dev that cannot start fails the test, never hangs it.
  const spawnError = new Promise<never>((_, fail) => child.once("error", fail));
  spawnError.catch(() => {});
  const listed = async () =>
    (await request.get("/api/devices").then((r) => r.json())).devices.some((d: { name: string }) => d.name === FRESH);
  try {
    await Promise.race([new Promise((ok) => child.once("spawn", ok)), spawnError]);
    await expect
      .poll(
        async () =>
          (await request.get("/api/devices").then((r) => r.json())).devices.find((d: { name: string }) => d.name === FRESH)
            ?.channels?.tx?.length ?? 0,
        { timeout: 60_000 },
      )
      .toBe(2);
    // The one read: it starts the watch and answers with the first frame.
    // dstack-dev sends its first frame on its next 1 s tick, so it lands
    // ~0.2-1 s into the server's 1.5 s wait: a margin of ~0.5 s by design.
    // A miss here is a regression of the wait, not a flake.
    const r = await request.get(`/api/meters/${FRESH}`).then((x) => x.json());
    expect(r.frames).toBeGreaterThan(0);
    expect(r.age_ms).not.toBeNull();
    expect(r.error).toBeNull();
    expect(r.note).toBeNull();
    expect(r.tx.map((c: { label: string }) => c.label)).toEqual(["Out L", "Out R"]);
    expect(r.rx.map((c: { label: string }) => c.label)).toEqual(["In L", "In R"]);
  } finally {
    if (child.exitCode === null && child.pid !== undefined) {
      const exited = new Promise((x) => child.once("exit", x));
      child.kill("SIGTERM");
      await Promise.race([exited, spawnError]);
    }
    await expect.poll(listed, { timeout: 90_000, intervals: [2_000] }).toBe(false);
    await request.post("/api/forget", { data: { device: FRESH } });
  }
});
