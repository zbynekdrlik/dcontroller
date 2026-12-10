import { test, expect, type ConsoleMessage } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { asPerson, root, routed, nav } from "../env";

// A change made outside dcontroller (here a rename straight over ARC by the
// `arc_rename` helper, through dstack, as Dante Controller or a mixer would)
// shows in Changes once the next read sees it.
const DEVICE = "dc-e2e-device";
const rename = (arc: string, channel: number, label: string) =>
  execFileSync(resolve(root, "target/debug/examples/arc_rename"), [
    routed.ip,
    arc,
    "rx",
    String(channel),
    label,
  ]).toString();

// The list reads Slovak time, whatever zone the browser is in.
test.use({ timezoneId: "America/New_York" });

test("a channel renamed outside dcontroller shows in Changes", async ({ page }) => {
  test.setTimeout(120_000);
  // Its record of use is checked (#142): a person's browser (#223).
  await asPerson(page);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  await page.goto(`/#map/device/${DEVICE}`);
  await expect(page.getByTestId("map-what")).toContainText("4 TX · 4 RX", { timeout: 30_000 });

  const devices = await page.evaluate(() => fetch("/api/devices").then((r) => r.json()));
  const arc = devices.devices.find((d: { name: string }) => d.name === DEVICE).address;
  expect(rename(arc, 3, "Ext 3")).toBe("Ext 3\n");
  try {
    // The next read (within 30 s) sees it and logs it as made outside.
    await expect
      .poll(
        async () => {
          const log = await page.evaluate(() => fetch("/api/changes").then((r) => r.json()));
          return log.find((e: { what: string; name_after: string }) => e.what === "rx" && e.name_after === "Ext 3");
        },
        { timeout: 45_000, intervals: [2_000] },
      )
      .toMatchObject({ user: "outside dcontroller", kind: "rename", rx_channel: 3, name_before: "Spare 3", ok: true });
    await nav(page, "changes");
    const row = page.getByTestId("change-row").filter({ hasText: "Ext 3" }).first();
    await expect(row).toContainText("outside dcontroller");
    await expect(row).toContainText(`rename RX 3 @ ${DEVICE}`);
    // The device's name is a link to its place on the Map (#123).
    await expect(row.getByTestId("dev-link")).toHaveAttribute("href", `#map/device/${DEVICE}`);
    const logged = await page.evaluate(() => fetch("/api/changes").then((r) => r.json()));
    const at = logged.find((e: { name_after: string }) => e.name_after === "Ext 3").at;
    await expect(row).toContainText(new Date(at * 1000).toLocaleString("sk-SK", { timeZone: "Europe/Bratislava" }));
    await expect(row).toContainText("Spare 3");
    // #142: `#changes/<device>` lists only what concerns that device (the
    // Map's "Changes of" link); one with no change lists nothing of it.
    await page.goto(`/#changes/${DEVICE}`);
    await expect(page.getByTestId("changes-only")).toHaveText(`only ${DEVICE}`);
    await expect(page.getByTestId("change-row").filter({ hasText: "Ext 3" }).first()).toBeVisible();
    await page.goto("/#changes/no-such-device");
    await expect(page.getByTestId("changes-only")).toHaveText("only no-such-device");
    await expect(page.getByTestId("change-row")).toHaveCount(0);
    await page.getByTestId("changes-every").click();
    await expect(page).toHaveURL(/#changes$/);
    await expect(page.getByTestId("change-row").filter({ hasText: "Ext 3" }).first()).toBeVisible();
    // #142: what is opened in the app is recorded; the page lists it, the
    // most opened first, each a link back to it.
    await page.goto(`/#map/device/${DEVICE}`);
    await expect(page.getByTestId("map-title")).toHaveText(DEVICE, { timeout: 30_000 });
    await page.goto("/#changes");
    await page.getByTestId("changes-usage").click();
    const used = page.getByTestId("usage-row").filter({ hasText: `device/${DEVICE}` });
    await expect(used.first()).toBeVisible({ timeout: 10_000 });
    await expect(used.first().locator("a")).toHaveAttribute("href", `#map/device/${DEVICE}`);
    const usage = await page.evaluate(() => fetch("/api/usage").then((r) => r.json()));
    expect(usage.days).toBe(30);
    expect(usage.rows.some((r: any) => r.view === "changes")).toBe(true);
  } finally {
    rename(arc, 3, "Spare 3");
    // The other tests see the device as it was: wait until a read has it back.
    await expect
      .poll(
        async () => {
          const d = await page.evaluate(() => fetch("/api/devices").then((r) => r.json()));
          const dev = d.devices.find((x: { name: string }) => x.name === "dc-e2e-device");
          return dev?.channels?.rx?.find((r: { channel: number }) => r.channel === 3)?.label;
        },
        { timeout: 45_000, intervals: [2_000] },
      )
      .toBe("Spare 3");
  }
  expect(msgs).toEqual([]);
});

// #175: a subscription changed from another controller's address shows
// that address. The test device is a dstack device, which keeps who asked
// for each subscription change; the helper re-patches it from 10.199.0.6
// (isolated.sh), not from the server's own address.
const OTHER = "10.199.0.6";
const subscribe = (arc: string, rx: number, ch: string, dev: string) =>
  execFileSync(resolve(root, "target/debug/examples/arc_subscribe"), [OTHER, arc, String(rx), ch, dev]).toString();

test("a subscription changed from another controller names its address", async ({ page }) => {
  test.setTimeout(150_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  await page.goto(`/#map/device/${DEVICE}`);
  await expect(page.getByTestId("map-what")).toContainText("4 TX · 4 RX", { timeout: 30_000 });
  const devices = await page.evaluate(() => fetch("/api/devices").then((r) => r.json()));
  const arc = devices.devices.find((d: { name: string }) => d.name === DEVICE).address;
  // RX 4 "Spare 4" starts unsubscribed; the test leaves it so. Its source
  // is a device nobody runs: no flow starts, so the device's flows (and the
  // later specs' slots and connections) stay as they were.
  expect(subscribe(arc, 4, "Far 1", "dc-e2e-nobody")).toBe("Far 1@dc-e2e-nobody\n");
  try {
    const entry = () =>
      page.evaluate(() =>
        fetch("/api/changes")
          .then((r) => r.json())
          .then((log: any[]) => log.find((e) => e.kind === "subscription" && e.rx_channel === 4 && e.after?.channel === "Far 1")),
      );
    await expect.poll(entry, { timeout: 45_000, intervals: [2_000] }).toMatchObject({
      user: "outside dcontroller",
      rx_device: DEVICE,
      message: "seen on the network: changed outside dcontroller",
    });
    const logged = await entry();
    expect(logged.controller).toMatch(/^10\.199\.0\.6:\d+$/);
    await nav(page, "changes");
    const row = page
      .getByTestId("change-row")
      .filter({ hasText: "outside dcontroller" })
      .filter({ hasText: "Far 1" })
      .first();
    await expect(row.getByTestId("change-controller")).toHaveText(`by ${logged.controller}`);
  } finally {
    expect(subscribe(arc, 4, "-", "-")).toBe("none\n");
  }
  // The removal, from the same address, is named too.
  await expect
    .poll(
      () =>
        page.evaluate(() =>
          fetch("/api/changes")
            .then((r) => r.json())
            .then((log: any[]) => log.find((e) => e.kind === "subscription" && e.rx_channel === 4 && !e.after)?.controller),
        ),
      { timeout: 45_000, intervals: [2_000] },
    )
    .toMatch(/^10\.199\.0\.6:\d+$/);
  expect(msgs).toEqual([]);
});

// The page's choices hold while the device list changes (main CI run
// 48474671180: "What is opened" was chosen, then a read after the outside
// rename changed the list, the page was built again and its table went).
// The page is mounted once while it shows: a changed device list reads its
// changes again in place (no rebuild, no flash), and only coming to it from
// another page, by the menu or an address, opens it on everything again.
test("the Changes page keeps its filter while the device list changes", async ({ page }) => {
  test.setTimeout(90_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await page.goto("/#changes");
  await expect(page.getByTestId("changes-filter")).toBeVisible({ timeout: 30_000 });
  await page.getByTestId("changes-usage").click();
  await expect(page.getByTestId("changes-usage")).toHaveClass(/\bon\b/);
  await expect(page.getByTestId("usage-summary").or(page.getByTestId("usage-empty"))).toBeVisible();
  // A mark on the filter goes with any rebuild of the page.
  await page.getByTestId("changes-filter").evaluate((e) => ((e as HTMLElement).dataset.e2eMark = "1"));
  // Every device read from now on differs from the one before (the server's
  // real answer, one label changed per read), as after a rename.
  let n = 0;
  const devices = (u: URL) => u.pathname === "/api/devices";
  await page.route(devices, async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    const dev = body.devices.find((d: any) => d.name === DEVICE);
    n += 1;
    dev.channels.rx[0].label = `Spare 1 (${n})`;
    await route.fulfill({ response, json: body });
  });
  try {
    // A changed list reads the changes again: the page took it, and was not
    // built anew for it (the mark stands).
    const changesRead = (r: { url(): string }) => new URL(r.url()).pathname === "/api/changes";
    await page.waitForResponse(changesRead, { timeout: 40_000 });
    await page.waitForRequest(changesRead, { timeout: 40_000 });
    expect(n).toBeGreaterThanOrEqual(2);
    await expect(page.locator('[data-testid="changes-filter"][data-e2e-mark]')).toHaveCount(1);
    await expect(page.getByTestId("changes-usage")).toHaveClass(/\bon\b/);
    await expect(page.getByTestId("changes-all")).not.toHaveClass(/\bon\b/);
    await expect(page.getByTestId("usage-summary").or(page.getByTestId("usage-empty"))).toBeVisible();
    await expect(page.getByTestId("changes-table")).toBeHidden();
  } finally {
    await page.unrouteAll({ behavior: "wait" });
  }
  // Another page and back by the menu, then by an address: the page opens
  // on everything again.
  await nav(page, "clock");
  await expect(page.getByTestId("changes-filter")).toHaveCount(0);
  await nav(page, "changes");
  await expect(page.getByTestId("changes-all")).toHaveClass(/\bon\b/, { timeout: 15_000 });
  await page.getByTestId("changes-usage").click();
  await page.goto("/#clock");
  await expect(page.getByTestId("changes-filter")).toHaveCount(0);
  await page.goto("/#changes");
  await expect(page.getByTestId("changes-all")).toHaveClass(/\bon\b/, { timeout: 15_000 });
  expect(msgs).toEqual([]);
});

// Leaving the Changes page while its read is still out is quiet: the
// answer finds the page gone and changes nothing (#224 review: a read of
// the page's disposed list after the answer panicked the app).
test("leaving the Changes page while its read is out is quiet", async ({ page }) => {
  test.setTimeout(60_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await page.goto("/#clock");
  await expect(page.getByTestId("clock-table")).toBeVisible({ timeout: 30_000 });
  // The changes' answer comes 2 s late.
  let answered = 0;
  const changesApi = (u: URL) => u.pathname === "/api/changes";
  await page.route(changesApi, async (route) => {
    const response = await route.fetch();
    await new Promise((r) => setTimeout(r, 2_000));
    await route.fulfill({ response });
    answered += 1;
  });
  try {
    // Open it and leave at once, its first read still out.
    await nav(page, "changes");
    // The Changes page's own loading line (the app's has a testid).
    await expect(page.locator("p.status:not([data-testid])", { hasText: "Loading…" })).toBeVisible();
    await nav(page, "clock");
    await expect(page.getByTestId("clock-table")).toBeVisible({ timeout: 15_000 });
    await expect.poll(() => answered, { timeout: 15_000 }).toBeGreaterThanOrEqual(1);
    // The app still runs: the Changes page opens again and reads.
    await nav(page, "changes");
    await expect(page.getByTestId("changes-filter")).toBeVisible({ timeout: 15_000 });
  } finally {
    await page.unrouteAll({ behavior: "wait" });
  }
  expect(msgs).toEqual([]);
});

// The changes' reads come one per device-list change, and their answers
// can come late and out of order: an answer shows only when it is newer
// than the one shown, so a slow older one never puts older rows back, and
// answers still show while newer reads are out (on a rig the list changes
// on every poll). A source's number follows the device list (#176).
test("the Changes page shows the newest answer, never an older one, and follows a renumbering", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  // A log of one subscription to `Mix L` of the test device, its result
  // the answer's own name.
  const log = (name: string) => [
    {
      at: Math.floor(Date.now() / 1000),
      user: "local",
      kind: "subscription",
      rx_device: DEVICE,
      rx_channel: 2,
      rx_label: "Stage R",
      requested: { device: DEVICE, channel: "Mix L" },
      after: { device: DEVICE, channel: "Mix L" },
      ok: true,
      message: name,
    },
  ];
  // The first read answers at once; every later one is held until the
  // test answers it.
  const held: import("@playwright/test").Route[] = [];
  let reads = 0;
  await page.route((u: URL) => u.pathname === "/api/changes", async (route) => {
    reads += 1;
    if (reads === 1) await route.fulfill({ json: log("answer-1") });
    else held.push(route);
  });
  // Every device read differs from the one before; from `renumber` on, the
  // test device's `Mix L` is TX 9.
  let n = 0;
  let renumber = false;
  let renumbered = false;
  await page.route((u: URL) => u.pathname === "/api/devices", async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    const dev = body.devices.find((d: any) => d.name === DEVICE);
    n += 1;
    dev.channels.rx[0].label = `Spare 1 (${n})`;
    const now = renumber;
    if (now) dev.channels.tx.find((c: any) => c.label === "Mix L").channel = 9;
    await route.fulfill({ response, json: body });
    if (now) renumbered = true;
  });
  try {
    await page.goto("/#changes");
    const row = page.getByTestId("change-row").first();
    await expect(row).toContainText("answer-1", { timeout: 30_000 });
    await expect(row).toContainText(`${DEVICE} 1 · Mix L`);
    // Three reads out at once (2, 3, 4): answer 3 shows, then 2 comes
    // late and never shows, then 4 shows.
    await expect.poll(() => held.length, { timeout: 60_000 }).toBeGreaterThanOrEqual(3);
    await page.evaluate(() => {
      (window as any).e2eSeen = [];
      new MutationObserver(() => {
        const t = document.querySelector('[data-testid="changes-table"]')?.textContent ?? "";
        for (const a of ["answer-2"]) if (t.includes(a)) (window as any).e2eSeen.push(a);
      }).observe(document.body, { subtree: true, childList: true, characterData: true });
    });
    await held[1].fulfill({ json: log("answer-3") });
    await expect(row).toContainText("answer-3");
    await held[0].fulfill({ json: log("answer-2") });
    await held[2].fulfill({ json: log("answer-4") });
    await expect(row).toContainText("answer-4");
    expect(await page.evaluate(() => (window as any).e2eSeen)).toEqual([]);
    // The device list renumbers `Mix L`: the row follows (a read started
    // after the page has the renumbered list).
    renumber = true;
    await expect.poll(() => renumbered, { timeout: 30_000 }).toBe(true);
    const after = held.length;
    await expect.poll(() => held.length, { timeout: 30_000 }).toBeGreaterThan(after);
    await held[held.length - 1].fulfill({ json: log("answer-5") });
    await expect(row).toContainText(`${DEVICE} 9 · Mix L`);
  } finally {
    await page.unrouteAll({ behavior: "ignoreErrors" });
    for (const r of held) await r.fulfill({ json: log("late") }).catch(() => {});
  }
  expect(msgs).toEqual([]);
});
