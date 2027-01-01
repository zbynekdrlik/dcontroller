import { execFileSync } from "node:child_process";
import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";

// #163: the server checks each connected subscription against its
// transmitter's TX flows. dstack's own device (global-setup.ts) takes its RX
// "Stage L" from its own TX "Mix L" and, unlike Audinate hardware, makes a
// real unicast flow to itself for it: the live read names that flow on the
// RX row. dstack-dev cannot hold a flow with an empty slot (`tx-end` ends the
// whole flow, and the receiver then reports the subscription stopped), so
// the flagged path of such a slot (alarm, red line, tiles, log) is covered by the unit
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
  // Nothing is flagged: no alarm, and the Map's strip says nothing of it.
  await expect(page.getByTestId("carriage-alarm")).toHaveCount(0);
  await expect(page.getByTestId("map-tiles-top")).not.toContainText("not carried");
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

// #473: SongPlayer's flow to the FOH card stood on both sides and its packets
// were dropped on the way (SNV, 1.1.2027); every page said connected. The
// same here: a packet filter of this namespace drops what goes to the port
// the flow is received at, and nothing else.
test("a connection that gets nothing is said on every page, its row and its line, and goes when sound comes again", async ({
  page,
}) => {
  test.setTimeout(240_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await page.goto(`/#map/device/${DEVICE}`);
  await expect
    .poll(async () => (await stageL(page))?.state, { timeout: 90_000, intervals: [2_000] })
    .toBe("carried");
  const port = (await stageL(page))!.flow!.match(/:(\d+)$/)![1];
  const nft = (...args: string[]) => execFileSync("nft", args, { stdio: "pipe" });
  const alarm = page.getByTestId("carriage-alarm");
  try {
    nft("add", "table", "inet", "e2e_silent");
    nft("add", "chain", "inet", "e2e_silent", "in", "{ type filter hook input priority 0; }");
    nft("add", "rule", "inet", "e2e_silent", "in", "udp", "dport", port, "drop");
    await expect(alarm).toContainText(`Subscribed, but gets nothing: ${DEVICE}`, { timeout: 100_000 });
    await expect(alarm).toContainText("Stage L");
    const row = page
      .getByTestId("map-device-body")
      .getByTestId("rx-channel")
      .filter({ has: page.getByRole("cell", { name: "Stage L", exact: true }) });
    await expect(row.getByTestId("rx-carriage")).toHaveAttribute("data-state", "silent", { timeout: 15_000 });
    await expect(row.getByTestId("rx-carriage")).toHaveText(/nothing arrives, slot \d+ unicast/);
    await expect(row.getByTestId("rx-carriage")).toHaveClass(/bad/);
  } finally {
    nft("delete", "table", "inet", "e2e_silent");
  }
  await expect(alarm).toHaveCount(0, { timeout: 60_000 });
  expect((await stageL(page))!.state).toBe("carried");
  // Both ends of it are in the log of changes.
  const log = await page.evaluate(() => fetch("/api/changes").then((r) => r.text()));
  expect(log).toContain("nothing arrives, slot");
  expect(log).toContain("arrives again: slot");
  expect(msgs).toEqual([]);
});
