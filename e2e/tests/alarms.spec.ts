import { test, expect, type ConsoleMessage } from "@playwright/test";
import { DSYNC, EVENT, INTERCOM, VIDEO, allProblems, nav, problem } from "../env";

// The venue's alarms (#259 step 5): the box judges by itself what its
// readers see while a production runs, and every page shows the open ones
// in one line; the Map says each trouble once in its strip and has no such
// line (#454). The stand-ins lose pictures in every spec (the OBS input,
// the camera's capture, OBS's Dante audio), so with no production they are
// the Map's colours and no alarm; the hub's double says when one runs.
// The judge, the tracker and the restart are unit-tested with given times
// (`crates/server/src/alarms`); here the real loop, its waits included.

type Alarm = { key: string; words: string; last: string; project: string; start: number; end: number | null; reason: string | null; production: string };
type Alarms = { production: string | null; judged_s: number | null; open: Alarm[]; ended: Alarm[]; error: string | null };

const LOST = `lost:${VIDEO.conn}`;
// The stand-in camera loses pictures at its capture from its fourth read
// on (red at the Map's rate): its line's missing pictures are a part of that
// alarm (#259, second review).
const CAPTURE = `capture:${VIDEO.cam}`;
const CAPTURED = `${VIDEO.cam} capture: `;
const LINE = `event:${EVENT.line}`;
const CLOCK = `clock-service:${DSYNC.up}`;
const PAGES = ["routing", "meters", "switches", "scenes", "events", "clock", "network", "changes", "rig-test"];

const tell = (url: string, method = "POST") => fetch(`http://${url}`, { method }).then((r) => r.json());

test("what goes wrong during a production is an alarm on every page until it ends", async ({ page }) => {
  test.setTimeout(480_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const alarms = async (): Promise<Alarms> => (await page.request.get("/api/alarms")).json();
  const plan = async () => {
    const e = await (await page.request.get("/api/events")).json();
    return [e.stop, e.running];
  };
  // The suite's test device starves on a busy runner and really loses
  // packets (#395): its alarm is true and not what this spec makes.
  const open = async () => (await alarms()).open.map((a) => a.key).filter((k) => !k.startsWith("losing:")).sort();
  const ended = async (key: string) => (await alarms()).ended.filter((a) => a.key === key).map((a) => a.reason);
  const lostNow = async () => {
    const v = await (await page.request.get("/api/video")).json();
    return v.connections.find((c: { id: string }) => c.id === VIDEO.conn)?.lost_5m ?? 0;
  };

  // No production: the line loses pictures, the Map is red, no alarm.
  await expect.poll(lostNow, { timeout: 120_000 }).toBeGreaterThan(1);
  await expect.poll(async () => (await alarms()).production, { timeout: 30_000 }).toBe("off");
  const before = await alarms();
  expect(await open()).toEqual([]);
  expect(before.judged_s).toBeLessThan(20);
  const read = page.waitForResponse((r) => r.url().endsWith("/api/alarms") && r.ok());
  await allProblems(page);
  await page.goto("/#map");
  await read;
  const line = page.getByTestId("alarms");
  await expect(page.getByTestId("map")).toBeVisible();
  // The event set is no alarm while no event is near (#345).
  const event = page.getByTestId("map-tiles-top").getByTestId("tile-event");
  const onAir = page.getByTestId("map-tiles-top").getByTestId("tile-on-air");
  await expect(event).toHaveClass(/\bidle\b/, { timeout: 30_000 });
  await expect(event.locator(".tile-value")).toHaveText("1 not ready");
  await expect(onAir).toHaveCount(0);
  await nav(page, "network");
  await expect(line).toHaveCount(0);

  try {
    // It starts, and a clock loses its lock.
    await tell(`${INTERCOM.at}/_test/live?on=1`);
    await tell(`${DSYNC.up}/lock?locked=0`, "GET");
    const all = [CAPTURE, CLOCK, `event:${EVENT.missing}`, `lost:dante:${VIDEO.obs}:dante-input`].sort();
    await expect.poll(open, { timeout: 150_000, intervals: [2_000] }).toEqual(all);
    const a = (await alarms()).open.find((x) => x.key === CAPTURE)!;
    expect(a.words).toMatch(new RegExp(`^${CAPTURED}\\d+ pictures lost in 5 min$`));
    expect([a.project, a.production, a.end, a.reason]).toEqual(["vstack", "on", null, null]);

    // Its line on the page: each by its newest words, the clock's too, so
    // the clock alarm does not say it again.
    await expect(line).toContainText(CAPTURED, { timeout: 15_000 });
    await expect(line).toHaveAttribute("role", "alert");
    await expect(line).toContainText(`${DSYNC.up} clock: PTP not locked (mode ACQ)`);
    await expect(line).toContainText(`${EVENT.missing} off: not on the Dante network`);
    await expect(page.getByTestId("dsync-alarm")).toHaveCount(0);
    await expect(line.getByTestId("alarm-open").filter({ hasNotText: / loses what (it receives|comes from) / })).toHaveCount(4);
    // Nothing in the plan of events, but a production stops the work.
    expect(await plan()).toEqual([true, null]);
    // A production makes the event due: on the Map each trouble once, by its
    // name and red, no line under the strip.
    await nav(page, "map");
    await expect(onAir).toHaveText("On air", { timeout: 15_000 });
    await expect(problem(page, EVENT.missing).locator(".tile-value")).toHaveText("not on the Dante network", { timeout: 15_000 });
    await expect(problem(page, EVENT.missing)).toHaveClass(/\bbad\b/);
    await expect(event).toHaveCount(0);
    await expect(line).toHaveCount(0);
    // Of the open alarms only OBS's own sound has no entry of the Map's: the
    // clock's, the camera's and the event's are said there already.
    const strip = page.getByTestId("map-tiles-top");
    const red = () => strip.locator("a.tile.bad").evaluateAll((l) => l.map((t) => `${(t as HTMLElement).dataset.testid}: ${(t as HTMLElement).innerText.replace(/\s+/g, " ")}`));
    const once = async (words: RegExp) => (await red()).filter((t) => words.test(t));
    await expect.poll(() => once(/^alarm-open: (?!.* loses what )/), { timeout: 15_000 }).toEqual([expect.stringMatching(new RegExp(`^alarm-open: ${VIDEO.obs} Dante audio: \\d+ samples lost in 5 min$`))]);
    expect(await once(/capture/)).toEqual([expect.stringMatching(new RegExp(`^map-problem: ${VIDEO.cam} .*capture`))]);
    expect(await once(new RegExp(DSYNC.up))).toEqual([expect.stringMatching(/^tile-clock: Clock .*dsync not locked/)]);
    expect(await once(new RegExp(EVENT.missing))).toEqual([`event-trouble: ${EVENT.missing} not on the Dante network`]);
    // The same as a table.
    await nav(page, "map-tables");
    await expect(problem(page, EVENT.missing)).toBeVisible();
    await expect(line).toHaveCount(0);
    await tell(`${DSYNC.up}/lock?locked=1`, "GET");
    await tell(`${VIDEO.nodes}/_test/still?on=1`, "GET");
    for (const slug of PAGES) {
      await nav(page, slug);
      await expect(line, slug).toBeVisible();
      await expect(line, slug).toContainText(CAPTURED);
    }
    // An alarm links its place on the Map.
    await line.getByTestId("alarm-open").filter({ hasText: CAPTURED }).click();
    await expect(page).toHaveURL(new RegExp(`#map/device/${VIDEO.cam}$`));
    await expect(page.getByTestId("map-title")).toContainText(VIDEO.cam);
    await nav(page, "network");

    // Its frames stand still: the event's entry is the one alarm of the
    // line, what it lost a part of it.
    await expect.poll(open, { timeout: 90_000, intervals: [2_000] }).toContain(LINE);
    expect(await open()).not.toContain(LOST);
    await expect(line).toContainText(`${EVENT.line} not working: no frames`, { timeout: 15_000 });
    await tell(`${VIDEO.nodes}/_test/still?on=0`, "GET");
    // The clock locked again: over once it stayed so.
    await expect.poll(() => ended(CLOCK), { timeout: 90_000, intervals: [2_000] }).toEqual(["over"]);
    await expect(line).not.toContainText(DSYNC.up, { timeout: 15_000 });
    await expect.poll(() => ended(LINE), { timeout: 90_000, intervals: [2_000] }).toEqual(["over"]);
    // It still loses pictures: a part of its camera's capture alarm, never
    // one of its own.
    expect(await open()).toContain(CAPTURE);
    expect(await open()).not.toContain(LOST);
  } finally {
    await tell(`${VIDEO.nodes}/_test/still?on=0`, "GET");
    await tell(`${DSYNC.up}/lock?locked=1`, "GET");
    await tell(`${INTERCOM.at}/_test/live?on=0`);
  }
  // The production over: its open alarms end with that reason, the line
  // goes while the pictures are still lost.
  await expect.poll(open, { timeout: 120_000, intervals: [2_000] }).toEqual([]);
  expect((await ended(CAPTURE))[0]).toBe("the production ended");
  expect(await ended(`event:${EVENT.missing}`)).toEqual(["the production ended"]);
  expect((await alarms()).production).toBe("off");
  expect(await plan()).toEqual([false, null]);
  await expect(line).toHaveCount(0, { timeout: 15_000 });
  expect(await lostNow()).toBeGreaterThan(1);
  for (const a of (await alarms()).ended) expect(a.end!, a.key).toBeGreaterThanOrEqual(a.start);
  expect(msgs).toEqual([]);
});
