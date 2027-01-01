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
// were dropped on the way (SNV, 1.1.2027); every page said connected. dstack's
// own receiver cannot stand in for the card: with its packets dropped by a
// packet filter it lets go of the flow after 6 s and says "Unresolved" itself
// (tried here, 1.1.2027). So the server's real answer carries the state the
// card's check gets; how it comes to it is in the unit tests of `latency.rs`
// and `dante.rs`.
test("a connection that gets nothing is said on every page and on its row", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await page.goto(`/#map/device/${DEVICE}`);
  await expect
    .poll(async () => (await stageL(page))?.state, { timeout: 90_000, intervals: [2_000] })
    .toBe("carried");
  const alarm = page.getByTestId("carriage-alarm");
  await expect(alarm).toHaveCount(0);

  let silent = true;
  await page.route("**/api/devices", async (route) => {
    const answer = await route.fetch();
    const d = (await answer.json()) as { devices: { name: string; carriage?: Check[] }[] };
    const check = d.devices.find((x) => x.name === DEVICE)?.carriage?.find((c) => c.rx_label === "Stage L");
    if (silent && check) Object.assign(check, { state: "silent", flagged: true });
    await route.fulfill({ response: answer, json: d });
  });
  await expect(alarm).toContainText(`Subscribed, but gets nothing: ${DEVICE} 1 · Stage L`, { timeout: 30_000 });
  await expect(alarm).toContainText(/nothing arrives, slot \d+ unicast .* -> 10\.199\.0\.1:\d+/);
  const row = page
    .getByTestId("map-device-body")
    .getByTestId("rx-channel")
    .filter({ has: page.getByRole("cell", { name: "Stage L", exact: true }) });
  const carriage = row.getByTestId("rx-carriage");
  await expect(carriage).toHaveAttribute("data-state", "silent");
  await expect(carriage).toHaveClass(/bad/);
  await expect(carriage).toContainText("nothing arrives");
  await expect(row.getByTestId("rx-status")).toHaveClass(/err/);

  silent = false;
  await expect(alarm).toHaveCount(0, { timeout: 30_000 });
  await expect(carriage).toHaveAttribute("data-state", "carried");
  await expect(row.getByTestId("rx-status")).toHaveClass(/ok/);
  await page.unrouteAll({ behavior: "wait" });
  expect(msgs).toEqual([]);
});

// #476: the same fault for real. The device's own packets to itself are
// dropped on the way, as songs-snv's filter dropped them to the FOH card:
// dstack's receiver lets go of the flow and says "Unresolved", and its
// transmitter (dstack 1.9.0) says in its record that the sound does not
// arrive. The suite's network is its own, so its packet filter is too.
test("a receiver its transmitter does not reach is said, until the sound arrives", async ({ page }) => {
  test.setTimeout(240_000);
  const nft = (rules: string) => execFileSync("/usr/sbin/nft", [rules]);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await page.goto(`/#map/device/${DEVICE}`);
  await expect
    .poll(async () => (await stageL(page))?.state, { timeout: 90_000, intervals: [2_000] })
    .toBe("carried");
  const alarm = page.getByTestId("carriage-alarm");
  await expect(alarm).toHaveCount(0);
  const row = page
    .getByTestId("map-device-body")
    .getByTestId("rx-channel")
    .filter({ has: page.getByRole("cell", { name: "Stage L", exact: true }) });

  // What a Dante device sends sound from (`deploy/dante-leg.nft`, `audio_udp`).
  nft(`table inet e2e_drop {
    chain in {
      type filter hook input priority 0;
      ip saddr 10.199.0.1 ip daddr 10.199.0.1 udp sport { 14336-14591, 29800-31879 } drop
    }
  }`);
  try {
    await expect(alarm).toContainText(`Subscribed, but gets nothing: ${DEVICE} 1 · Stage L`, { timeout: 60_000 });
    await expect(alarm).toContainText(/nothing arrives, .*-> 10\.199\.0\.1:\d+/);
    await expect(row.getByTestId("rx-carriage")).toHaveAttribute("data-state", "silent");
    await expect(row.getByTestId("rx-carriage")).toHaveClass(/bad/);
  } finally {
    nft("delete table inet e2e_drop");
  }
  await expect(alarm).toHaveCount(0, { timeout: 120_000 });
  await expect
    .poll(async () => (await stageL(page))?.state, { timeout: 90_000, intervals: [2_000] })
    .toBe("carried");
  expect(msgs).toEqual([]);
});
