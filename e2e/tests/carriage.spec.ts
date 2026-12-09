import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";

// #163: the server checks each connected subscription against its
// transmitter's TX flows. dstack's own device (global-setup.ts) takes its RX
// "Stage L" from its own TX "Mix L" and, unlike Audinate hardware, makes a
// real unicast flow to itself for it: the live read names that flow on the
// RX row. dstack-dev cannot hold a flow with an empty slot (`tx-end` ends the
// whole flow, and the receiver then reports the subscription stopped), so
// the flagged path (alarm, red line, tiles, log) is covered by the unit
// tests in crates/server/src/carriage and crates/web/src/carriage.rs.
const DEVICE = "dc-e2e-device";

type Check = { rx_label: string; state: string; flow?: string; flagged: boolean; tx_channel?: number };
const stageL = (page: Page) =>
  page.evaluate(
    (dev) =>
      fetch("/api/devices")
        .then((r) => r.json())
        .then(
          (d: { devices: { name: string; carriage?: Check[] }[] }) =>
            d.devices.find((x) => x.name === dev)?.carriage?.find((c) => c.rx_label === "Stage L") ?? null,
        ),
    DEVICE,
  );

test("a subscription a live flow carries names its flow on the RX row, with no alarm", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await page.goto(`/#map/device/${DEVICE}`);

  // The periodic read reads the device's TX flows because a listed
  // receiver (itself) subscribes to it; a spec before this one may have
  // ended the flow for a moment, so wait for the carried state.
  await expect
    .poll(async () => (await stageL(page))?.state, { timeout: 90_000, intervals: [2_000] })
    .toBe("carried");
  const check = (await stageL(page))!;
  expect(check.flagged).toBe(false);
  expect(check.tx_channel).toBe(1);
  // A unicast flow from the device to itself, Mix L (TX 1) in a slot.
  expect(check.flow).toMatch(/^slot \d+ unicast (\d+|-)(,(\d+|-))* -> 10\.199\.0\.1:\d+$/);
  expect(check.flow!.split(" ")[3].split(",")).toContain("1");

  const row = page
    .getByTestId("map-device-body")
    .getByTestId("rx-channel")
    .filter({ has: page.getByRole("cell", { name: "Stage L", exact: true }) });
  const carriage = row.getByTestId("rx-carriage");
  await expect(carriage).toHaveText(/^flow slot \d+ unicast .* -> 10\.199\.0\.1:\d+$/, { timeout: 15_000 });
  await expect(carriage).toHaveAttribute("data-state", "carried");
  await expect(carriage).not.toHaveClass(/bad/);
  await expect(row.getByTestId("rx-status")).toHaveClass(/ok/);
  // Nothing is flagged: no alarm, the subscriptions tile says nothing of it.
  await expect(page.getByTestId("carriage-alarm")).toHaveCount(0);
  // (#221: the tile shows only in trouble; none with that word.)
  await expect(page.locator('[data-testid="tile-subs"]', { hasText: "not carried" })).toHaveCount(0);
  // Unsubscribed channels carry no check.
  await expect(
    page
      .getByTestId("map-device-body")
      .getByTestId("rx-channel")
      .filter({ has: page.getByRole("cell", { name: "Spare 3", exact: true }) })
      .getByTestId("rx-carriage"),
  ).toHaveCount(0);
  expect(msgs).toEqual([]);
});
