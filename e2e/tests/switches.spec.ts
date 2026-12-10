import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { SWITCHES, nav } from "../env";

// The switch ports (#215): two stand-in MikroTiks (`e2e/fake-switch.ts`),
// found by MNDP, read over SNMP every 10 s, their MAC tables every 30 s.

const DEVICE = "dc-e2e-device";
// The stand-in's 100 Mbit/s as a read 10 s after the last gives it.
const HUNDRED = /^(99|100|101) Mbit\/s$/;
// A peak is the busiest of every read: a stall of the stand-in or the
// reader lifts one read by a few percent.
async function peakOf(l: import("@playwright/test").Locator): Promise<number> {
  return Number(((await l.textContent()) ?? "").replace(/ Mbit\/s$/, ""));
}

type Port = { name: string; up: boolean; in_bps: number | null; fcs: number; uplink_to: string | null; macs: { name: string }[] };
type Sw = { identity: string; state: string; ports: Port[] };

const port = (s: Sw | undefined, name: string) => s?.ports.find((p) => p.name === name);

async function switches(page: Page): Promise<Sw[]> {
  const r = await page.evaluate(() => fetch("/api/switches?secs=3600").then((r) => r.json()));
  return r.switches;
}

function consoleOf(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

test("the switches tab lists each switch's ports, who is on them, the load and the FCS errors", async ({ page }) => {
  test.setTimeout(150_000);
  const msgs = consoleOf(page);
  // Their own every-day page (#221, out of the Network page).
  await page.goto("/#switches");
  // Two reads 10 s apart give a rate; the MAC table names the ports.
  await expect
    .poll(
      async () => {
        const all = await switches(page);
        const a = all.find((s) => s.identity === SWITCHES.sw1);
        const b = all.find((s) => s.identity === SWITCHES.sw2);
        return {
          states: [a?.state, b?.state],
          // 100 Mbit/s, give or take the reads' timing.
          rate: Math.round((port(a, "ether1")?.in_bps ?? 0) / 1e6),
          named: (port(a, "ether1")?.macs ?? []).some((m) => m.name.includes(DEVICE)),
          up: port(a, "sfp-sfpplus1")?.uplink_to,
          fcs: (port(b, "ether5")?.fcs ?? 0) > 0,
        };
      },
      { timeout: 90_000, intervals: [2_000] },
    )
    .toEqual({ states: ["ok", "ok"], rate: 100, named: true, up: SWITCHES.sw2, fcs: true });

  await expect(page.getByTestId("sw-page")).toHaveAttribute("data-state", "bad", {
    timeout: 20_000,
  });
  const part = page.getByTestId("sw-page");
  await expect(part.getByTestId("sw-summary")).toHaveText(/^2 switches · 6 ports up · FCS on 1 port$/, { timeout: 20_000 });
  // The switch in trouble first.
  await expect(part.getByTestId("sw-switch")).toHaveCount(2);
  await expect(part.getByTestId("sw-switch").first()).toHaveAttribute("data-switch", SWITCHES.sw2);

  const sw1 = part.locator(`[data-testid="sw-switch"][data-switch="${SWITCHES.sw1}"]`);
  await expect(sw1.getByTestId("sw-state")).toHaveText("clean");
  await expect(sw1.getByTestId("sw-state")).toHaveAttribute("data-state", "ok");
  const e1 = sw1.locator('[data-testid="sw-port"][data-port="ether1"]');
  await expect(e1.getByTestId("sw-port-speed")).toHaveText("1G");
  await expect(e1.getByTestId("sw-port-who")).toContainText(DEVICE);
  await expect(e1.getByTestId("sw-port-in")).toHaveText(HUNDRED, { timeout: 20_000 });
  await expect(e1.getByTestId("sw-port-out")).toHaveText("10 Mbit/s");
  // Load is a neutral bar (10 % of 1G), never red.
  await expect(e1.getByTestId("sw-port-load")).toContainText("10 %");
  await expect(e1.getByTestId("sw-port-fcs")).not.toHaveClass(/\bbad\b/);
  // The uplink names the switch behind it.
  const up = sw1.locator('[data-testid="sw-port"][data-port="sfp-sfpplus1"]');
  await expect(up.getByTestId("sw-port-who")).toHaveText(`→ ${SWITCHES.sw2}`);
  await expect(up.getByTestId("sw-port-who")).toHaveClass(/\buplink\b/);
  await expect(up.getByTestId("sw-port-speed")).toHaveText("10G");
  // A port with no link: down, last.
  const e3 = sw1.locator('[data-testid="sw-port"][data-port="ether3"]');
  await expect(e3.getByTestId("sw-port-speed")).toHaveText("down");
  await expect(e3).toHaveClass(/\bdown\b/);
  await expect(sw1.getByTestId("sw-port").last()).toHaveAttribute("data-port", "ether3");

  // The other switch: its FCS errors red, its port first.
  const sw2 = part.locator(`[data-testid="sw-switch"][data-switch="${SWITCHES.sw2}"]`);
  await expect(sw2.getByTestId("sw-state")).toHaveText("FCS on 1");
  await expect(sw2.getByTestId("sw-state")).toHaveAttribute("data-state", "bad");
  await expect(sw2.getByTestId("sw-port").first()).toHaveAttribute("data-port", "ether5");
  const fcs = sw2.locator('[data-testid="sw-port"][data-port="ether5"]').getByTestId("sw-port-fcs");
  await expect(fcs).toHaveClass(/\bbad\b/);
  expect(Number(await fcs.textContent())).toBeGreaterThan(0);

  // A click opens the port's chart under its row: in, out, the link speed.
  await e1.click();
  const detail = sw1.getByTestId("sw-detail");
  await expect(detail.getByTestId("sw-detail-title")).toHaveText(`${SWITCHES.sw1} · ether1`);
  await expect(detail.locator('[data-testid="sw-tile"][data-tile="speed"] b')).toHaveText("1 Gbit/s", { timeout: 20_000 });
  await expect
    .poll(() => peakOf(detail.locator('[data-testid="sw-tile"][data-tile="peak"] b')), { timeout: 20_000 })
    .toBeGreaterThanOrEqual(99);
  expect(await peakOf(detail.locator('[data-testid="sw-tile"][data-tile="peak"] b'))).toBeLessThanOrEqual(110);
  await expect(detail.locator('[data-testid="sw-tile"][data-tile="fcs"] b')).toHaveText("0");
  const chart = detail.getByTestId("sw-chart");
  await expect(chart.locator(".u-legend")).toContainText("in", { timeout: 20_000 });
  await expect(chart.locator(".u-legend")).toContainText("out");
  await expect(chart.locator(".u-legend")).toContainText("link 1 Gbit/s");
  // The FCS port's chart carries red marks.
  await sw2.locator('[data-testid="sw-port"][data-port="ether5"]').click();
  await expect(sw1.getByTestId("sw-detail")).toHaveCount(0);
  const d2 = sw2.getByTestId("sw-detail");
  await expect(d2.locator('[data-testid="sw-tile"][data-tile="fcs"] b')).toHaveClass(/bad-text/, { timeout: 20_000 });
  await expect.poll(() => d2.getByTestId("sw-chart").getAttribute("data-late-marks"), { timeout: 20_000 }).not.toBe("0");

  // The range is one choice for the whole part; its figures follow it. It
  // opens on the hour, its own choice (the Map's opens on 5 min, #235).
  await expect(part.locator('[data-testid="sw-range"][data-range="3600"]')).toHaveClass(/\bon\b/);
  const asked = page.waitForRequest((r) => r.url().includes("/api/switches?secs=300"));
  await part.locator('[data-testid="sw-range"][data-range="300"]').click();
  await asked;
  await expect(part.locator('[data-testid="sw-range"][data-range="300"]')).toHaveClass(/\bon\b/);
  await expect(d2.locator('[data-testid="sw-tile"][data-tile="fcs"] small')).toHaveText("FCS (5 min)");
  // The same row again closes it.
  await sw2.locator('[data-testid="sw-port"][data-port="ether5"]').click();
  await expect(part.getByTestId("sw-detail")).toHaveCount(0);

  expect(msgs).toEqual([]);
});

test("a device moved to another port is a change, and its history follows it", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = consoleOf(page);
  await page.goto("/#network");
  // Placed on sw1 ether2 first.
  await expect
    .poll(
      async () => {
        const d = await page.evaluate(() => fetch("/api/switches/devices?secs=3600").then((r) => r.json()));
        return d.devices.find((x: { mac: string }) => x.mac === SWITCHES.mover)?.now;
      },
      { timeout: 90_000, intervals: [3_000] },
    )
    .toMatchObject({ switch: SWITCHES.sw1, port: "ether2", speed_mbit: 2500 });
  const move = await fetch(`http://${SWITCHES.control}/_test/move?to=sw2`, { method: "POST" });
  expect(move.status).toBe(204);
  try {
    // Seen on the new port on two MAC rounds (30 s apart): a logged move.
    await expect
      .poll(
        async () => {
          const log = await page.evaluate(() => fetch("/api/changes").then((r) => r.json()));
          return log.find((e: { kind: string; rx_label: string }) => e.kind === "port" && e.rx_label === SWITCHES.mover);
        },
        { timeout: 150_000, intervals: [3_000] },
      )
      .toMatchObject({
        user: "switch read",
        what: "move",
        name_before: `${SWITCHES.sw1} ether2`,
        name_after: `${SWITCHES.sw2} ether5`,
        ok: true,
      });
    await nav(page, "changes");
    const row = page.locator('[data-testid="change-row"][data-kind="port"]').filter({ hasText: SWITCHES.mover }).first();
    await expect(row).toContainText("switch read");
    await expect(row).toContainText(`${SWITCHES.sw1} ether2`);
    await expect(row).toContainText(`${SWITCHES.sw2} ether5`);

    // The Devices tab: on its new port, its FCS errors there, and a click
    // lists where it was: the new port first, then the old one.
    await nav(page, "switches");
    const part = page.getByTestId("sw-page");
    await part.locator('[data-testid="sw-tab"][data-value="devices"]').click();
    await expect(part.locator('[data-testid="sw-tab"][data-value="devices"]')).toHaveClass(/\bon\b/);
    const dev = part.locator(`[data-testid="sw-device"][data-mac="${SWITCHES.mover}"]`);
    await expect(dev.getByTestId("sw-device-now")).toHaveText(`${SWITCHES.sw2} · ether5`, { timeout: 30_000 });
    await expect(dev.getByTestId("sw-device-fcs")).toHaveClass(/\bbad\b/, { timeout: 30_000 });
    await dev.click();
    const stints = part.getByTestId("sw-device-detail").getByTestId("sw-stint");
    await expect(stints).toHaveCount(2);
    await expect(stints.nth(0).getByTestId("sw-stint-at")).toHaveText(`${SWITCHES.sw2} · ether5`);
    await expect(stints.nth(0)).toHaveAttribute("data-now", "true");
    await expect(stints.nth(1).getByTestId("sw-stint-at")).toHaveText(`${SWITCHES.sw1} · ether2`);
    await expect(stints.nth(1)).toHaveAttribute("data-now", "false");
    // The test device's NIC, named by its Dante devices, on sw1 ether1.
    const nic = part.getByTestId("sw-device").filter({ hasText: DEVICE });
    await expect(nic.getByTestId("sw-device-now")).toHaveText(`${SWITCHES.sw1} · ether1`);
    await expect.poll(() => peakOf(nic.getByTestId("sw-device-peak")), { timeout: 20_000 }).toBeGreaterThanOrEqual(99);
    expect(await peakOf(nic.getByTestId("sw-device-peak"))).toBeLessThanOrEqual(110);
    // No drops on its port: the Drops column says 0, not red.
    await expect(nic.getByTestId("sw-device-drops")).toHaveText("0");
    await expect(nic.getByTestId("sw-device-drops")).not.toHaveClass(/\bbad\b/);
  } finally {
    await fetch(`http://${SWITCHES.control}/_test/reset`, { method: "POST" });
  }
  expect(msgs).toEqual([]);
});
