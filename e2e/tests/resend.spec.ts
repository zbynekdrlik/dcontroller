import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { nav, newEntries, root, routed, run } from "../env";

// Resend on the Map line (#219, dstack #524, mockup v2): two dstack-dev of
// the `normal` profile, a source that serves resends (10.199.0.4) and a
// receiver whose endpoint asks (10.199.0.3). Since dstack v0.6.313 (#164)
// the link is on by itself; the line's one action switches it off and on,
// confirmed and logged. The namespace loses nothing by itself, so netem
// drops a share of the flow's packets to the receiver (its RX flow ports):
// the receiver asks them again, the server reads what it recovered, and the
// line, its tiles and its chart show it; dropping the resends too leaves
// holes still missing, the line turns red, and after 60 s without a lease
// the receiver's own record says why, amber on its box. The source renamed
// outside dcontroller (#217): a link switched off stays off under the new
// name only with the confirmed re-route, and back. The test device
// (`low_latency`) lists no link, so its line has no switch; a receiver
// older than v0.6.313 (the real answer passed on as one) has one on every
// line, and a refusal shows at it.
const DEVICE = "dc-e2e-device";
const SOURCE = "dc-e2e-resend-src";
const RESEND = "dc-e2e-resend";
const LINE = `#map/link/${SOURCE}/${RESEND}`;
const SELF = `#map/link/${DEVICE}/${DEVICE}`;
// The receiver's RX flow ports (slot 0 of the dstack range: 29800 + 0..7)
// and its resend port (31848), on its address.
const RX_PORTS = ["29800", "0xfff8"];
const RESEND_PORT = ["31848", "0xffff"];
const ARC = resolve(root, "target/debug/examples/arc_rename");
const RENAMED = "dc-e2e-resend-new";

function watch(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

// `tc` inside the namespace (iproute2; root there, as isolated.sh maps it).
function tc(...args: string[]) {
  execFileSync("tc", args, { env: { ...process.env, PATH: `${process.env.PATH}:/usr/sbin:/sbin` } });
}

// Packets to the receiver's address and `port` (value, mask) go to the
// prio band `band`, whose netem drops `loss`.
function drop(band: number, port: string[], loss: string) {
  tc("qdisc", "add", "dev", "lo", "parent", `1:${band}`, "handle", `${band}0:`, "netem", "loss", loss);
  tc(
    "filter", "add", "dev", "lo", "protocol", "ip", "parent", "1:0", "prio", String(band), "u32",
    "match", "ip", "dst", "10.199.0.3/32", "match", "ip", "protocol", "17", "0xff",
    "match", "ip", "dport", port[0], port[1], "flowid", `1:${band}`,
  );
}

function device(file: string, ip: string, name: string): ChildProcess {
  const config = resolve(run, `${name}.toml`);
  const state = resolve(run, `${name}-state.toml`);
  rmSync(state, { force: true });
  writeFileSync(config, readFileSync(resolve(root, `e2e/fixtures/${file}`), "utf8") + `state_file = "${state}"\n`);
  return spawn(
    resolve(root, "target/debug/dstack-dev"),
    ["--config", config, "--ip", ip, "--clock", "system", "--control", resolve(run, `${name}-control.sock`)],
    { stdio: "ignore" },
  );
}

async function stop(child: ChildProcess) {
  if (child.exitCode === null && child.pid !== undefined) {
    const exited = new Promise((x) => child.once("exit", x));
    child.kill("SIGTERM");
    await exited;
  }
}

test("a resend link is on by itself, recovers what the network lost, shows what stays missing and why, is switched only on a confirmed click, stays off through a confirmed re-route, and a refusal shows at the button", async ({ page }) => {
  test.setTimeout(900_000);
  const msgs = watch(page);
  const json = async (path: string) => (await page.request.get(path)).json();
  const lineFrom = async (from: string) => ((await json("/api/links")).resend as any[]).find((l) => l.from === from && l.to === RESEND) ?? null;
  const line = () => lineFrom(SOURCE);
  const answers = async () => ((await json("/api/links")).resend_devices as any[]).map((d) => `${d.device} ${d.ability}`);
  // The resend entries, the newest first (as the log lists them).
  const logged = async () => ((await json("/api/changes")) as any[]).filter((e) => e.kind === "resend");
  const listed = async () => ((await json("/api/devices")).devices as any[]).map((d) => d.name);
  // Every switch the page asks of the server.
  const posts: string[] = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/resend")) posts.push(r.postData() ?? "");
  });
  const children = [device("resend-source.toml", "10.199.0.4", SOURCE), device("resend-device.toml", "10.199.0.3", RESEND)];
  // A dstack-dev that cannot start fails the test, never hangs it.
  const failed = Promise.race(children.map((c) => new Promise<never>((_, fail) => c.once("error", fail))));
  failed.catch(() => {});
  let shaped = false;
  // The source's name while the spec renamed it (#217).
  let renamed = "";
  try {
    await Promise.race([Promise.all(children.map((c) => new Promise((ok) => c.once("spawn", ok)))), failed]);
    await expect.poll(async () => ((await json("/api/devices")).devices as any[]).find((d) => d.name === RESEND)?.channels?.rx?.length ?? 0, { timeout: 60_000 }).toBe(2);
    await expect.poll(listed, { timeout: 60_000 }).toContain(SOURCE);
    const sub = await page.request.post("/api/subscription", {
      data: { rx_device: RESEND, rx_channel: 1, source: { channel: "Out L", device: SOURCE } },
    });
    expect((await sub.json()).ok).toBe(true);
    // The receivers answer their resend state with their ability; the link
    // is on by itself and works.
    await expect.poll(answers, { timeout: 30_000 }).toEqual(expect.arrayContaining([`${RESEND} asks`, `${DEVICE} low_latency`]));
    await expect.poll(async () => (await line())?.state, { timeout: 60_000 }).toBe("granted");
    expect(await line()).toMatchObject({ on: true, automatic: true });
    const before = await logged();

    await page.goto(`/${LINE}`);
    const button = page.getByTestId("map-resend");
    await expect(button).toHaveText("Resend: on", { timeout: 30_000 });
    await expect(button).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByTestId("map-title")).toHaveText(`${SOURCE} → ${RESEND}`);
    await expect(page.getByTestId("map-state")).toContainText("resend on", { timeout: 15_000 });

    // A dismissed confirm asks the server nothing.
    page.once("dialog", (d) => d.dismiss());
    await button.click();
    await expect(button).toBeEnabled();
    expect(posts).toEqual([]);
    expect(newEntries(before, await logged())).toEqual([]);

    // Switched off, then on: the question names the line; the state read
    // again before the answer shows, so the button is free and says the
    // new state at once.
    const press = async (to: "on" | "off") => {
      let asked = "";
      page.once("dialog", (d) => {
        asked = d.message();
        d.accept();
      });
      await button.click();
      await expect(page.getByTestId("map-resend-note")).toHaveText(`Resend ${to}`, { timeout: 15_000 });
      await expect(button).toBeEnabled({ timeout: 1_000 });
      await expect(button).toHaveText(`Resend: ${to}`, { timeout: 1_000 });
      await expect(button).toHaveAttribute("aria-pressed", to === "on" ? "true" : "false");
      expect(asked).toBe(
        `Switch resend ${to}: ${RESEND} ← ${SOURCE}?\nLost packets from ${SOURCE} are ${to === "on" ? "asked again" : "no longer asked again"}.`,
      );
      expect(JSON.parse(posts[posts.length - 1])).toEqual({ receiver: RESEND, source: SOURCE, on: to === "on" });
      const was = to === "on" ? "off" : "on";
      expect((await logged())[0]).toMatchObject({ user: "local", rx_device: RESEND, rx_label: SOURCE, name_before: was, name_asked: to, name_after: to, ok: true, message: `switched ${to}` });
    };
    await press("off");
    await expect(page.getByTestId("map-state")).toContainText("resend off", { timeout: 15_000 });
    expect(await line()).toMatchObject({ on: false, state: "off" });
    await press("on");
    expect(posts.length).toBe(2);
    // The source answers: on and working.
    await expect.poll(async () => (await line())?.state, { timeout: 30_000 }).toBe("granted");
    await expect(page.getByTestId("map-state")).toContainText("resend on", { timeout: 15_000 });
    const hash = await page.evaluate(() => location.hash);
    const label = page.locator(`[data-testid="map-label"][data-edge="${hash}"]`);
    // Its recovered in the window stands next to the latency once there is
    // any (a run before this one within 5 min left its counts).
    const was = (await line()).recovered[0];

    // The network loses a tenth of the flow's packets: asked again and
    // recovered, read by the server, on the line, its tiles and its chart.
    tc("qdisc", "add", "dev", "lo", "root", "handle", "1:", "prio", "bands", "5", "priomap", "1", "2", "2", "2", "1", "2", "0", "0", "1", "1", "1", "1", "1", "1", "1", "1");
    shaped = true;
    drop(4, RX_PORTS, "10%");
    await expect.poll(async () => (await line())?.recovered?.[0] ?? 0, { timeout: 60_000, intervals: [2_000] }).toBeGreaterThan(was);
    await expect(label).toContainText(/↻ [1-9]/, { timeout: 30_000 });
    // Its latency not recorded yet (the recorder reads a new receiver's
    // flows within a minute): the panel says so and still shows the
    // resend tiles (the server's real answer, its latency left out).
    const history = (u: URL) => u.pathname === `/api/history/${RESEND}`;
    await page.route(history, async (route) => {
      const response = await route.fetch();
      const body = await response.json();
      body.flows = [];
      await route.fulfill({ response, json: body });
    });
    await expect(page.getByTestId("map-nothing")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("map-recovered").locator(".v")).not.toHaveText("0", { timeout: 30_000 });
    await page.unroute(history);
    // Its latency recorded: the tiles and the chart with its resend bars.
    const now = () => Math.floor(Date.now() / 1000);
    await expect.poll(async () => ((await json(`/api/history/${RESEND}?from=${now() - 300}&to=${now()}`)).flows as any[]).length, { timeout: 90_000, intervals: [2_000] }).toBeGreaterThan(0);
    await expect(page.getByTestId("map-nothing")).toHaveCount(0, { timeout: 30_000 });
    await expect(page.getByTestId("map-recovered").locator(".v")).not.toHaveText("0", { timeout: 30_000 });
    await expect(page.getByTestId("map-chart")).not.toHaveAttribute("data-resend-marks", "0", { timeout: 30_000 });
    await expect(page.getByTestId("map-chart")).toHaveAttribute("data-resend-marks", /^[1-9]/);

    // Its resends lost as well: holes stay open, the line is in trouble.
    const missed = (await line()).missing[0];
    drop(5, RESEND_PORT, "100%");
    await expect.poll(async () => (await line())?.missing?.[0] ?? 0, { timeout: 90_000, intervals: [2_000] }).toBeGreaterThan(missed);
    // The page reads the links on its own 10 s poll (the chip may be red
    // already: a source that stops answering is not working).
    await expect(page.getByTestId("map-state")).toContainText("still missing in the last", { timeout: 30_000 });
    await expect(page.getByTestId("map-state")).toHaveClass(/bad/);
    await expect(page.getByTestId("map-missing")).toHaveClass(/bad/, { timeout: 30_000 });
    await expect(label).toContainText(/ missing/, { timeout: 30_000 });
    // dstack v0.6.278 (#219): the receiver's own count of what it gave up,
    // said in the tile's hover.
    expect((await line()).exact).toBe(true);
    await expect(page.getByTestId("map-missing")).toHaveAttribute("title", /own count of packets given up/);
    // No lease for 60 s: the receiver's own ARC record says why (dstack
    // v0.6.313), amber on its box, the source in the hover.
    const word = async () => ((await json("/api/devices")).devices as any[]).find((d) => d.name === RESEND)?.resend_missing ?? null;
    await expect.poll(word, { timeout: 150_000, intervals: [2_000] }).toBe("silent");
    await page.goto("/#map");
    const box = page.locator(`g.node[data-node="${RESEND}"]:not(.row):not(.machine)`);
    await expect(box.getByTestId("map-node-resend")).toHaveText("resend: no answer", { timeout: 30_000 });
    await expect(box.getByTestId("map-node-resend")).toHaveClass(/\bwarn\b/);
    await expect(box.locator(":scope > title")).toContainText(`lost packets are not asked again from ${SOURCE}`);
    // #395: the receiver counts what never came, by its transmitter (dstack
    // 1.4.0). The line is red by its own words already, so the count is in
    // its hover and the box says nothing twice.
    const lost = async () => ((await json("/api/losses")).nodes as any[]).find((n) => n.device === RESEND);
    const from = async () => (((await lost())?.flows ?? []) as any[]).find((f) => f.from === SOURCE)?.recent?.gaps ?? 0;
    expect((await lost()).recent.gaps).toBeGreaterThan(100);
    expect(await from()).toBeGreaterThan(100);
    const edge = page.locator(`[data-testid="map-edge"][data-from="${SOURCE}"][data-to="${RESEND}"]`);
    await expect(edge.locator("title")).toContainText(/\dk? dropouts in [1-5] min/, { timeout: 30_000 });
    await expect(box.getByTestId("map-node-losing")).toHaveCount(0);
    tc("qdisc", "del", "dev", "lo", "root");
    shaped = false;
    // The lease is back, and the word goes.
    await expect.poll(word, { timeout: 90_000, intervals: [2_000] }).toBeNull();
    await expect(box.getByTestId("map-node-resend")).toHaveCount(0, { timeout: 30_000 });

    // Switched off before the source is renamed: somebody's choice.
    await page.goto(`/${LINE}`);
    await expect(button).toHaveText("Resend: on", { timeout: 30_000 });
    await press("off");
    // #395: with nobody asking again, the packets that never come are the
    // line's own trouble: red, how many, once its counts of the resend are
    // out of the way.
    await page.route("**/api/links", async (route) => {
      const response = await route.fetch();
      const body = await response.json();
      for (const l of body.resend) if (l.to === RESEND) [l.missing, l.recovered] = [[0, 0, 0, 0], [0, 0, 0, 0]];
      await route.fulfill({ response, json: body });
    });
    await expect(label).toContainText(/\dk? dropouts in [1-5] min/, { timeout: 30_000 });
    await expect(edge).toHaveAttribute("data-state", "bad");
    await page.unroute("**/api/links");

    // #217: the source renamed over its ARC (as Dante Controller does). The
    // server knows it across the rename by its MAC on its ARC port, its
    // known devices written every 30 s: the MAC read, then one write.
    const arc = ((await json("/api/devices")).devices as any[]).find((d) => d.name === SOURCE).address as string;
    const known = async (name: string) => {
      await expect
        .poll(async () => ((await json("/api/devices")).devices as any[]).find((d) => d.name === name)?.network?.[0]?.mac ?? "", { timeout: 60_000 })
        .not.toBe("");
      await page.waitForTimeout(31_000);
    };
    const follows = async (from: string, to: string) => {
      expect(execFileSync(ARC, [routed.ip, arc, "device", "0", to]).toString().trim()).toBe(to);
      renamed = to === SOURCE ? "" : to;
      await page.goto(`/#map/device/${to}`);
      const card = page.getByTestId("map-dev-renamed");
      await expect(card).toBeVisible({ timeout: 120_000 });
      const seen = await logged();
      page.once("dialog", (d) => d.accept());
      await card.getByTestId("renamed-reroute").click();
      // The answer says what the re-route did to the link.
      await expect(page.getByTestId("renamed-note")).toHaveText(`Re-routed 1 receiver to ${to} · resend links moved to ${to}: ${RESEND}`, { timeout: 30_000 });
      // The link switched off moved with the confirmed re-route: the old
      // name forgotten, the new one off, read back, each in Changes.
      await expect.poll(async () => (await lineFrom(to))?.state ?? "", { timeout: 60_000 }).toBe("off");
      const why = `with the re-route of ${from} to ${to}`;
      const [off, on] = await logged();
      expect(newEntries(seen, await logged()).length).toBe(2);
      expect(on).toMatchObject({ user: "local", rx_device: RESEND, rx_label: from, name_before: "off", name_asked: "on", name_after: "on", ok: true, message: `switched on (${why})` });
      expect(off).toMatchObject({ user: "local", rx_device: RESEND, rx_label: to, name_before: "on", name_asked: "off", name_after: "off", ok: true, message: `switched off (${why})` });
    };
    await known(SOURCE);
    await follows(SOURCE, RENAMED);
    // The re-routed line's switch is still off.
    await page.goto(`/#map/link/${RENAMED}/${RESEND}`);
    await expect(page.getByTestId("map-title")).toHaveText(`${RENAMED} → ${RESEND}`, { timeout: 30_000 });
    await expect(page.getByTestId("map-resend")).toHaveText("Resend: off", { timeout: 30_000 });
    // Renamed back: the link follows back on the confirmed re-route.
    await known(RENAMED);
    await follows(RENAMED, SOURCE);

    // The line is on the page only from its next read after the re-route:
    // till then the panel shows the worst line, the old name's.
    await page.goto(`/${LINE}`);
    await expect(page.getByTestId("map-title")).toHaveText(`${SOURCE} → ${RESEND}`, { timeout: 30_000 });
    await expect(button).toHaveText("Resend: off", { timeout: 30_000 });
    await press("on");
    await expect.poll(async () => (await line())?.state, { timeout: 30_000 }).toBe("granted");

    // Unsubscribed: no flow, so no link and nothing to switch, on the
    // receiver's own panel either.
    const unsub = await page.request.post("/api/subscription", { data: { rx_device: RESEND, rx_channel: 1, source: null } });
    expect((await unsub.json()).ok).toBe(true);
    await expect.poll(async () => (await line())?.on ?? false, { timeout: 30_000 }).toBe(false);
    await page.goto(`/#map/device/${RESEND}`);
    await expect(page.getByTestId("map-changes")).toBeVisible({ timeout: 30_000 });
    await expect(button).toHaveCount(0);

    // The test device is `low_latency`: it never asks and lists no link, so
    // its own line has no switch.
    await page.goto(`/${SELF}`);
    await expect(page.getByTestId("map-act-latency")).toBeVisible({ timeout: 30_000 });
    await expect(button).toHaveCount(0);
    // A receiver older than v0.6.313 has a switch on every line (the real
    // answer passed on as one); the device's refusal is real: the key stays
    // at the button, its words in the hover.
    await page.route("**/api/links", async (route) => {
      const response = await route.fetch();
      const body = await response.json();
      for (const d of body.resend_devices) d.automatic = false;
      await route.fulfill({ response, json: body });
    });
    await expect(button).toHaveText("Resend: off", { timeout: 30_000 });
    page.once("dialog", (d) => d.accept());
    await button.click();
    const note = page.getByTestId("map-resend-note");
    await expect(note).toHaveText("refused: low_latency", { timeout: 15_000 });
    await expect(note).toHaveClass(/bad/);
    await expect(note).toHaveAttribute("title", /^refused: low_latency \(/);
    await expect(button).toHaveText("Resend: off");
    expect((await logged())[0]).toMatchObject({ rx_device: DEVICE, rx_label: DEVICE, name_asked: "on", name_after: "off", ok: false });
    await page.unroute("**/api/links");

    // Changes names each switch.
    await nav(page, "changes");
    const rows = page.locator('[data-testid="change-row"][data-kind="resend"]');
    await expect(rows.first()).toContainText(`resend @ ${DEVICE} ← ${DEVICE}`, { timeout: 15_000 });
    // This run's nine (off, on, off, the two of each re-route, on, the
    // refusal), whatever earlier runs left.
    expect(newEntries(before, await logged()).length).toBe(9);
    await expect(rows.filter({ hasText: `resend @ ${RESEND} ← ${SOURCE}` }).nth(1)).toBeVisible();
  } finally {
    if (shaped) tc("qdisc", "del", "dev", "lo", "root");
    if (renamed) {
      try {
        const arc = ((await json("/api/devices")).devices as any[]).find((d) => d.name === renamed)?.address;
        if (arc) execFileSync(ARC, [routed.ip, arc, "device", "0", SOURCE]);
      } catch {}
    }
    // The devices go; their state files are removed at the next start.
    await page.request.post("/api/subscription", { data: { rx_device: RESEND, rx_channel: 1, source: null } }).catch(() => {});
    for (const c of children) await stop(c);
    await expect
      .poll(async () => (await listed()).filter((n) => n === RESEND || n === SOURCE).length, { timeout: 90_000, intervals: [2_000] })
      .toBe(0);
    for (const name of [RESEND, SOURCE, RENAMED]) await page.request.post("/api/forget", { data: { device: name } });
  }
  expect(msgs).toEqual([]);
});
