import { expect, test } from "@playwright/test";

const DEVICE = "dc-e2e-device";

// The loss counts of a dstack device (#340): camera-box's rig test reads
// them over the API before and after its recording. No page shows them.
test("the API gives a dstack device's loss counts, and a later read is newer", async ({ request }) => {
  test.setTimeout(90_000);
  const read = async () =>
    (await request.get("/api/losses").then((r) => r.json())).nodes.find((n: { device: string }) => n.device === DEVICE);
  await expect.poll(async () => (await read())?.device, { timeout: 40_000 }).toBe(DEVICE);
  const first = await read();
  expect(first.run_start_unix_ms).toBeGreaterThan(0);
  expect(first.read_unix_ms).toBeGreaterThan(first.run_start_unix_ms);
  expect(typeof first.rx.packets).toBe("number");
  expect(typeof first.tx.packets).toBe("number");

  await expect.poll(async () => (await read()).read_unix_ms, { timeout: 20_000 }).toBeGreaterThan(first.read_unix_ms);
  const later = await read();
  expect(later.run_start_unix_ms).toBe(first.run_start_unix_ms);
  expect(later.rx.gaps).toBeGreaterThanOrEqual(first.rx.gaps);
});
