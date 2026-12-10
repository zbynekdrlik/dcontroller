import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { nav } from "../env";

// A device's addressing (#224, dstack v0.6.276): the panel's `what` line
// says how each interface takes its address; "Set IP…" opens a dialog whose
// Set sends exactly what it names, dstack's own refusal shows there; while
// a configuration waits for the next reboot, "Reboot" (confirmed) applies
// it. Every set and reboot is in Changes. The test device is dstack's real
// device: it answers its network info (DHCP, nothing configured) and takes
// no addressing write (its address is its host's), so a write in the
// server's subnet is sent and not confirmed; a pending configuration, which
// it never has, is the server's real /api/devices answer passed on with
// one. A confirmed write and the reboot's return are unit-tested with a
// stand-in device (`crates/server/src/netcfg/tests.rs`).
const DEVICE = "dc-e2e-device";

function watch(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

test("a device's addressing shows in its panel; Set IP… sends only what its dialog names, dstack's refusal shows there; Reboot only while a configuration waits; each in Changes", async ({ page }) => {
  test.setTimeout(150_000);
  const msgs = watch(page);
  const json = async (path: string) => (await page.request.get(path)).json();
  const logged = async () => ((await json("/api/changes")) as any[]).filter((e) => e.kind === "addressing");
  const posts: string[] = [];
  page.on("request", (r) => {
    const path = new URL(r.url()).pathname;
    if (path === "/api/addressing" || path === "/api/reboot") posts.push(`${path} ${r.postData()}`);
  });
  // The test device's network read (every 30 s).
  await expect
    .poll(async () => ((await json("/api/devices")).devices as any[]).find((d) => d.name === DEVICE)?.network?.length ?? 0, { timeout: 60_000 })
    .toBeGreaterThan(0);
  const port = ((await json("/api/devices")).devices as any[]).find((d) => d.name === DEVICE).network[0];
  expect(port).toMatchObject({ static_ip: false, reboot_needed: false, configured: null });

  await page.goto(`/#map/device/${DEVICE}`);
  await expect(page.getByTestId("map-what")).toContainText(`${port.ip} · DHCP`, { timeout: 30_000 });
  await expect(page.getByTestId("map-what")).not.toContainText("reboot needed");
  await expect(page.getByTestId("map-reboot")).toHaveCount(0);

  // Opened and cancelled: nothing sent.
  const dialog = page.getByTestId("netcfg-dialog");
  await page.getByTestId("map-set-ip").click();
  await expect(dialog).toBeVisible();
  await expect(page.getByTestId("netcfg-title")).toHaveText(`Set IP of ${DEVICE}`);
  await expect(page.getByTestId("netcfg-now")).toHaveText(`primary now: ${port.ip} · DHCP`);
  // One interface: no picker.
  await expect(page.getByTestId("netcfg-port")).toHaveCount(0);
  await expect(page.locator('[data-testid="netcfg-mode"][data-value="dhcp"]')).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("netcfg-ip")).toHaveCount(0);
  await expect(page.getByTestId("netcfg-sends")).toHaveText("primary → DHCP");
  await page.getByTestId("netcfg-cancel").click();
  await expect(dialog).toHaveCount(0);
  expect(posts).toEqual([]);

  // A gateway and a DNS server that differ: refused before anything is
  // read or sent (dstack has not proven their order in the write on a
  // device), at the dialog; the DNS server follows the gateway while the
  // two are one address.
  await page.getByTestId("map-set-ip").click();
  await page.locator('[data-testid="netcfg-mode"][data-value="static"]').click();
  await expect(page.getByTestId("netcfg-ip")).toHaveValue(port.ip);
  await page.getByTestId("netcfg-ip").fill("10.55.0.10");
  await page.getByTestId("netcfg-mask").fill("255.255.255.0");
  await page.getByTestId("netcfg-gateway").fill("10.55.0.1");
  await expect(page.getByTestId("netcfg-dns")).toHaveValue("10.55.0.1");
  await page.getByTestId("netcfg-dns").fill("");
  await expect(page.getByTestId("netcfg-sends")).toHaveText("primary → static 10.55.0.10/24 · gw 10.55.0.1");
  await page.getByTestId("netcfg-set").click();
  const note = page.getByTestId("netcfg-note");
  await expect(note).toHaveText(
    "refused: the gateway (10.55.0.1) and the DNS server (0.0.0.0) differ: dstack has not proven their order in the write on a device yet, so set both to one address: nothing sent",
    { timeout: 15_000 },
  );
  await expect(note).toHaveClass(/warn/);
  await expect(dialog).toBeVisible();
  await expect(page.getByTestId("netcfg-cancel")).toHaveText("Close");
  expect((await logged())[0]).toMatchObject({ user: "local", what: "set", rx_device: DEVICE, rx_label: "primary", ok: false, name_asked: "primary static 10.55.0.10/24 · gw 10.55.0.1" });

  // One address for both, outside the server's subnet: dstack refuses
  // before anything is sent (the server would not reach the device after
  // its reboot), at the dialog.
  await page.getByTestId("netcfg-dns").fill("10.55.0.1");
  await expect(page.getByTestId("netcfg-sends")).toHaveText("primary → static 10.55.0.10/24 · gw 10.55.0.1 · DNS 10.55.0.1");
  await page.getByTestId("netcfg-set").click();
  await expect(note).toHaveText(
    "refused: the asking PC is outside the new subnet: it would not reach the device after the reboot: nothing sent",
    { timeout: 15_000 },
  );
  const asked = (gw: string) => ({ mode: "static", ip: "10.55.0.10", netmask: "255.255.255.0", gateway: "10.55.0.1", dns: gw });
  expect(posts.map((p) => JSON.parse(p.split(" ").slice(1).join(" ")))).toEqual([
    { device: DEVICE, port: 0, addressing: asked("") },
    { device: DEVICE, port: 0, addressing: asked("10.55.0.1") },
  ]);
  const refused = (await logged())[0];
  expect(refused).toMatchObject({ what: "set", ok: false, name_asked: "primary static 10.55.0.10/24 · gw 10.55.0.1 · DNS 10.55.0.1" });
  expect(refused.name_before).toContain(`primary DHCP ${port.ip}`);

  // In the server's subnet: sent; the test device takes no write, so it is
  // not confirmed, said at the dialog and in Changes with what it runs.
  await page.getByTestId("netcfg-ip").fill("10.199.0.77");
  await page.getByTestId("netcfg-gateway").fill("10.199.0.254");
  await expect(page.getByTestId("netcfg-dns")).toHaveValue("10.199.0.254");
  await page.getByTestId("netcfg-set").click();
  await expect(note).toHaveText(
    "sent, but the device does not show it (not confirmed): a dstack device takes no addressing write, its address is its PC's",
    { timeout: 20_000 },
  );
  const unconfirmed = (await logged())[0];
  expect(unconfirmed).toMatchObject({ what: "set", ok: false, name_asked: "primary static 10.199.0.77/24 · gw 10.199.0.254 · DNS 10.199.0.254" });
  expect(unconfirmed.name_after).toContain(`primary DHCP ${port.ip}`);

  // DHCP, which it runs: taken.
  await page.locator('[data-testid="netcfg-mode"][data-value="dhcp"]').click();
  await expect(page.getByTestId("netcfg-ip")).toHaveCount(0);
  await page.getByTestId("netcfg-set").click();
  await expect(note).toHaveText("set: primary DHCP; the device runs it already", { timeout: 15_000 });
  await expect(note).toHaveClass(/ok/);
  expect((await logged())[0]).toMatchObject({ what: "set", ok: true, name_asked: "primary DHCP" });
  await page.getByTestId("netcfg-cancel").click();
  await expect(dialog).toHaveCount(0);
  expect(posts.length).toBe(4);

  // A configuration waiting for the next reboot (the server's real answer
  // passed on with one): the line says so and Reboot is offered.
  const devices = (u: URL) => u.pathname === "/api/devices";
  await page.route(devices, async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    const dev = body.devices.find((d: any) => d.name === DEVICE);
    dev.network[0].configured = { mode: "static", ip: "10.199.0.77", netmask: "255.255.255.0", gateway: "10.199.0.254", dns: "10.199.0.254" };
    dev.network[0].reboot_needed = true;
    await route.fulfill({ response, json: body });
  });
  await expect(page.getByTestId("map-what")).toContainText(`${port.ip} · DHCP · reboot needed`, { timeout: 15_000 });
  const reboot = page.getByTestId("map-reboot");
  await expect(reboot).toBeVisible();
  // A dismissed confirm sends nothing.
  page.once("dialog", (d) => d.dismiss());
  await reboot.click();
  await expect(reboot).toBeEnabled();
  expect(posts.filter((p) => p.startsWith("/api/reboot"))).toEqual([]);
  // Confirmed: the question names what it applies; the server reads the
  // device itself, finds nothing waiting and sends no reboot.
  let question = "";
  page.once("dialog", (d) => {
    question = d.message();
    d.accept();
  });
  await reboot.click();
  await expect(page.getByTestId("map-reboot-note")).toHaveText(
    "refused: nothing is configured for the next reboot: no reboot needed",
    { timeout: 15_000 },
  );
  expect(question).toBe(`Reboot ${DEVICE}?\nIt applies: primary static 10.199.0.77/24 · gw 10.199.0.254 · DNS 10.199.0.254.\nIts audio stops until it is back.`);
  expect(posts.filter((p) => p.startsWith("/api/reboot"))).toEqual([`/api/reboot {"device":"${DEVICE}"}`]);
  expect((await logged())[0]).toMatchObject({ user: "local", what: "reboot", rx_device: DEVICE, ok: false });

  // dstack v0.6.280's outcomes (dstack issue 588), which the test device
  // never gives (it has nothing pending, and takes no reboot): the server's
  // real answer (its refusal, nothing sent) passed on with the outcome a
  // real device gives. The reboot takes seconds now (it waits until the
  // device goes silent): Reboot stays off until the answer.
  const outcomes: [boolean, string][] = [
    [true, "done, the device went silent: it restarts, its audio stops until it is back"],
    [false, "sent, but the device never went silent: it still answered after 8 s, not confirmed (not sent again)"],
  ];
  for (const [ok, message] of outcomes) {
    const rebootApi = (u: URL) => u.pathname === "/api/reboot";
    await page.route(rebootApi, async (route) => {
      const response = await route.fetch();
      const body = await response.json();
      expect(body.ok).toBe(false);
      await new Promise((r) => setTimeout(r, 1500));
      await route.fulfill({ response, json: { ...body, ok, message } });
    });
    page.once("dialog", (d) => d.accept());
    await reboot.click();
    await expect(reboot).toBeDisabled();
    const note = page.getByTestId("map-reboot-note");
    await expect(note).toHaveText(message, { timeout: 15_000 });
    await expect(note).toHaveClass(ok ? /muted/ : /bad/);
    await expect(reboot).toBeEnabled();
    await page.unroute(rebootApi);
  }
  await page.unroute(devices);

  // Changes names each.
  await nav(page, "changes");
  const rows = page.locator('[data-testid="change-row"][data-kind="addressing"]');
  await expect(rows.first()).toContainText(`reboot @ ${DEVICE}`, { timeout: 15_000 });
  await expect(rows.filter({ hasText: `set IP of primary @ ${DEVICE}` }).first()).toBeVisible();
  expect(msgs).toEqual([]);
});
