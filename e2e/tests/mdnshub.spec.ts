import { createServer, type Server } from "node:http";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type ConsoleMessage } from "@playwright/test";
import { INTERCOM, SERVICE, allProblems, nav, noLosses, problem, routed } from "../env";

// A PC's mDNS hub (#307, dstack's `dmdns`, dstack#612). The rig service's
// double is the PC's machine service and lists the hub, which answers with
// resolume-snv's real status (`fixtures/dmdns-status.json`) on the test
// device's address. The test device is past it by itself: dstack-dev tries
// no hub in the suite, so its ARC record says `dstack_mdns=process`. Then
// the hub dies during a production: the PC's box says it, the judge has one
// alarm.
const HUB = `${routed.ip}:18712`;
const KEY = `mdns-hub:${HUB}`;
const WORDS = "mDNS not through the PC's hub: restart the application";
const machine = { name: SERVICE.machine, addresses: [routed.ip] };
const entry = (id: string, app: string, at: string) => ({ id, app, status_url: `http://${at}/api/status`, active: "active", state: "on" });

async function startHub(): Promise<Server> {
  const real = JSON.parse(readFileSync(resolve(__dirname, "../fixtures/dmdns-status.json"), "utf8")) as object;
  const body = JSON.stringify({ ...real, machine, addresses: [] });
  const server = createServer((req, res) => {
    const ok = req.url === "/api/status";
    res.writeHead(ok ? 200 : 404, { "content-type": "application/json", connection: "close" });
    res.end(ok ? body : '{"error":"no such route"}');
  });
  const [host, port] = HUB.split(":");
  await new Promise<void>((done, fail) => {
    server.once("error", fail);
    server.listen(Number(port), host, done);
  });
  return server;
}

test("a device past its PC's mDNS hub is amber, a hub that dies is its PC's row and one alarm", async ({ page }) => {
  test.setTimeout(420_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const says = async (services: object[]) => {
    const status = { app: "machine", version: "1", health: "ok", problems: [], contract: 2, machine, state: "on", switchable: false, services };
    expect((await page.request.post(`http://${SERVICE.at}/_test/status`, { data: status })).ok()).toBe(true);
  };
  const hubs = async () => ((await (await page.request.get("/api/services")).json()) as { id: string; error: string | null }[]).filter((s) => s.id === HUB);
  const live = (on: number) => page.request.post(`http://${INTERCOM.at}/_test/live?on=${on}`);
  const own = entry("mediabox-status", "machine", SERVICE.at);
  const row = (name: string) => page.getByTestId("map").locator(`.node.row[data-node="${name}"]`);
  const device = row(SERVICE.device);
  const said = problem(page, SERVICE.device);

  // dstack-dev announces itself: its real ARC record says so.
  await expect
    .poll(async () => {
      const all = (await (await page.request.get("/api/devices")).json()).devices as { name: string; mdns_via: string | null }[];
      return all.find((x) => x.name === SERVICE.device)?.mdns_via;
    }, { timeout: 60_000 })
    .toBe("process");

  let hub: Server | null = null;
  try {
    // The PC without a hub: nothing to say of the device.
    await says([own]);
    await page.setViewportSize({ width: 1600, height: 1000 });
    await noLosses(page);
    await allProblems(page);
    await page.goto("/#map");
    await expect(device).toBeVisible({ timeout: 60_000 });
    await expect(device.locator("title").first()).not.toContainText("mDNS not through");
    await expect(page.getByTestId("map-tiles-top")).not.toContainText("mDNS not through");

    // Its hub runs: the device is amber, its row and the strip say what
    // to do; the hub itself is well, so no view says anything of it (#345:
    // what only keeps a PC running is a row while it is in trouble).
    hub = await startHub();
    await says([own, entry("dmdns", "dmdns", HUB)]);
    await expect(device.getByTestId("map-row-why").filter({ hasText: "mDNS not" })).toHaveClass(/\bwarn\b/, { timeout: 40_000 });
    await expect(device.locator("title").first()).toContainText(WORDS);
    await expect(said).toHaveClass(/\b(warn|bad)\b/);
    await expect(said.locator(".tile-value")).toContainText(WORDS);
    await expect(said).toHaveAttribute("href", `#map/device/${SERVICE.device}`);
    expect((await hubs()).map((h) => h.error)).toEqual([null]);
    await expect(row(HUB)).toHaveCount(0);
    await page.getByTestId("map-layer-video").click();
    await expect(row(SERVICE.at).or(page.getByTestId("map").locator(".node.video").first()).first()).toBeVisible();
    await expect(row(HUB)).toHaveCount(0);
    await page.getByTestId("map-layer-audio").click();

    // It dies during a production: its row says it, the device's no longer
    // asks for a restart; one alarm, which the strip says at the hub's row
    // and every other page in its line.
    await live(1);
    await new Promise((done) => hub!.close(done));
    hub = null;
    // A minute on the page (#345: what passes by itself is no colour).
    await expect(row(HUB).getByTestId("map-row-words")).toHaveText("not answering", { timeout: 120_000 });
    await expect(device.locator("title").first()).not.toContainText("mDNS not through");
    await expect(page.getByTestId("map-tiles-top")).not.toContainText("mDNS not through");
    type Alarm = { key: string; words: string; project: string };
    const open = async () => ((await (await page.request.get("/api/alarms")).json()).open as Alarm[]).filter((a) => a.key === KEY).map((a) => [a.words, a.project]);
    const words = `mDNS hub on ${SERVICE.machine} does not answer`;
    await expect.poll(open, { timeout: 120_000, intervals: [2_000] }).toEqual([[words, "dstack"]]);
    await expect(page.getByTestId("map-tiles-top").locator(`a.tile.bad[href="#map/service/${encodeURIComponent(HUB)}"]`)).toHaveCount(1, { timeout: 15_000 });
    await expect(page.getByTestId("alarms")).toHaveCount(0);
    await nav(page, "network");
    await expect(page.getByTestId("alarms")).toContainText(words, { timeout: 15_000 });
  } finally {
    await live(0);
    if (hub) await new Promise((done) => hub!.close(done));
    // Listed no more, then an older service again (as one-row.spec.ts).
    await says([own]);
    await expect.poll(async () => (await hubs()).length, { timeout: 40_000 }).toBe(0);
    await page.request.post(`http://${SERVICE.at}/_test/reset`);
  }
  // The production over: no alarm is left for the next spec.
  await expect.poll(async () => (await (await page.request.get("/api/alarms")).json()).open.length, { timeout: 120_000, intervals: [2_000] }).toBe(0);
  expect(msgs).toEqual([]);
});
