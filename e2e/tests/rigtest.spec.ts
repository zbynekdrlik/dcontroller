import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { writeFileSync } from "node:fs";
import { RIG, nav, newEntries } from "../env";

// The venue's on-demand rig test (#259 step 3, owner 18.12.2026: start
// the test, later read one report): the Rig test page starts it through
// a confirm, the box's server forwards it to the rig server (a stand-in,
// `startRig`) with its venue and token, shows it running, then its
// report: the verdict big, where the problem is, the failed step's lines
// first. A second start while it runs is the rig server's refusal in
// words; every start is in Changes.

function watchConsole(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

type Entry = {
  kind: string;
  what: string;
  rx_device: string;
  name_asked: string | null;
  name_after: string | null;
  ok: boolean;
  message: string;
};
type Sent = { auth: boolean; venue: string | null; kind: string | null; minutes: number | null };

const changes = async (page: Page) => (await (await page.request.get("/api/changes")).json()) as Entry[];
const sent = async (page: Page) => (await (await page.request.get(`http://${RIG.at}/_test/starts`)).json()) as Sent[];

test("the rig test: started through its confirm, running, its report by verdict and lines; a second start refused in words; every start in Changes", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs = watchConsole(page);
  expect((await page.request.post(`http://${RIG.at}/_test/reset`)).ok()).toBe(true);
  const before = await changes(page);
  const posted: string[] = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/rigtest/start")) posted.push(r.postData() ?? "");
  });
  try {
    await page.goto("/#map");
    await expect(page.getByTestId("map")).toBeVisible({ timeout: 30_000 });
    await nav(page, "rig-test");
    await expect(page).toHaveURL(/#rig-test$/);
    await expect(page.locator(".page-head h1")).toHaveText("Rig test");
    await expect(page.getByTestId("tab-rig-test")).toHaveClass(/\bon\b/);
    const p = page.getByTestId("rigtest-page");
    await expect(p.getByTestId("rigtest-venue")).toHaveText(RIG.venue);
    // Nothing of this venue yet; another venue's report never shows.
    await expect(p.getByTestId("rigtest-no-report")).toBeVisible();
    await expect(p.getByTestId("rigtest-report")).toHaveCount(0);
    await expect(p.getByTestId("rigtest-running-panel")).toHaveCount(0);

    // 10 minutes chosen first. A dismissed confirm sends nothing.
    await expect(p.locator('[data-testid="rigtest-minutes"].on')).toHaveAttribute("data-value", "10");
    const asked: string[] = [];
    page.once("dialog", (d) => {
      asked.push(d.message());
      void d.dismiss();
    });
    await p.getByTestId("rigtest-start").click();
    await expect.poll(() => asked.length).toBe(1);
    expect(asked).toEqual([`Start the rig test at ${RIG.venue} for 10 min?`]);
    expect(posted).toEqual([]);
    expect(await sent(page)).toEqual([]);

    // The token file is read at each start: a wrong one is the rig
    // server's 401, in words.
    writeFileSync(RIG.tokenFile, "e2e-not-the-rig-token\n");
    await p.locator('[data-testid="rigtest-minutes"][data-value="5"]').click();
    await expect(p.locator('[data-testid="rigtest-minutes"].on')).toHaveAttribute("data-value", "5");
    page.once("dialog", (d) => void d.accept());
    await p.getByTestId("rigtest-start").click();
    const note = p.getByTestId("rigtest-note");
    await expect(note).toHaveText("refused by the rig server: HTTP 401: no valid token");
    await expect(note).toHaveAttribute("data-ok", "false");
    writeFileSync(RIG.tokenFile, `${RIG.token}\n`);

    // The start: the confirm names the venue and the minutes; it runs.
    page.once("dialog", (d) => {
      asked.push(d.message());
      void d.accept();
    });
    await p.getByTestId("rigtest-start").click();
    await expect(note).toHaveText(new RegExp(`^started ${RIG.venue}-\\d+$`));
    await expect(note).toHaveAttribute("data-ok", "true");
    expect(asked[1]).toBe(`Start the rig test at ${RIG.venue} for 5 min?`);
    const id = (await note.textContent())!.replace("started ", "");
    const run = p.locator(`[data-testid="rigtest-running"][data-id="${id}"]`);
    await expect(run).toBeVisible();
    await expect(run).toContainText(RIG.venue);
    await expect(run).toContainText("5 min");
    // Its partial report (verdict null, no end) is listed by the rig server
    // while it runs: the page shows it as running, never as a report.
    await expect(p.locator(`[data-testid="rigtest-report"][data-id="${id}"]`)).toHaveCount(0);
    // Its start in local time (sk-SK: "18. 12. 2026 21:08:28").
    await expect(run).toContainText(/started \d{1,2}\. \d{1,2}\. \d{4} \d{1,2}:\d{2}:\d{2}/);
    // The rig server got this box's venue, the minutes chosen, and the
    // token only the second time.
    expect((await sent(page)).map((s) => [s.auth, s.venue, s.minutes])).toEqual([
      [false, RIG.venue, 5],
      [true, RIG.venue, 5],
    ]);

    // A second start while it runs: the rig server's refusal, in words.
    page.once("dialog", (d) => void d.accept());
    await p.getByTestId("rigtest-start").click();
    await expect(note).toHaveText(`refused by the rig server: HTTP 409: a rig test of ${RIG.venue} runs already (${id})`);
    await expect(run).toBeVisible();

    // Its report once it ends: the verdict big and red, where the
    // problem is, the failed step and its lines first.
    const report = p.locator(`[data-testid="rigtest-report"][data-id="${id}"]`);
    await expect(report).toBeVisible({ timeout: RIG.runMs + 30_000 });
    await expect(run).toHaveCount(0);
    await expect(p.getByTestId("rigtest-no-report")).toHaveCount(0);
    await expect(report).toHaveAttribute("data-verdict", "fail");
    const verdict = report.getByTestId("rigtest-verdict");
    await expect(verdict).toHaveText("FAIL");
    await expect(verdict).toHaveClass(/\bbad\b/);
    expect(await verdict.evaluate((e) => parseFloat(getComputedStyle(e).fontSize))).toBeGreaterThan(30);
    await expect(report.getByTestId("rigtest-summary")).toHaveText("problem in readiness");
    const steps = report.getByTestId("rigtest-step");
    await expect(steps).toHaveCount(3);
    expect(await steps.evaluateAll((s) => s.map((e) => [e.getAttribute("data-step"), e.getAttribute("data-ok")]))).toEqual([
      ["readiness", "false"],
      ["lease", "true"],
      ["clean-up", "true"],
    ]);
    await expect(steps.first().getByTestId("rigtest-line")).toHaveText(["resolume off: not answering", "stage display off: switched off"]);
    await expect(steps.nth(1).getByTestId("rigtest-line")).toHaveText([`held ${RIG.venue}-cams, strih-${RIG.venue}, stream-${RIG.venue}`]);
    await expect(p.locator(`[data-testid="rigtest-report"][data-id^="${RIG.other}"]`)).toHaveCount(0);
    await expect(p.getByTestId("rigtest-report")).toHaveCount(1);

    // Every start is in Changes (newest first): the 401, the run, the 409;
    // the dismissed one is not.
    const mine = newEntries(before, await changes(page)).filter((e) => e.kind === "rig-test");
    expect(mine.map((e) => [e.what, e.rx_device, e.ok, e.name_asked, e.name_after])).toEqual([
      ["start", RIG.venue, false, "5 min", null],
      ["start", RIG.venue, true, "5 min", id],
      ["start", RIG.venue, false, "5 min", null],
    ]);
    expect(mine[0].message).toBe(`refused by the rig server: HTTP 409: a rig test of ${RIG.venue} runs already (${id})`);
    expect(JSON.stringify(mine)).not.toContain(RIG.token);
    // And on the Changes page, by name.
    await nav(page, "changes");
    const row = page.locator('[data-testid="change-row"][data-kind="rig-test"]').filter({ hasText: `started ${id}` });
    await expect(row).toHaveCount(1, { timeout: 15_000 });
    await expect(row).toContainText(`rig test @ ${RIG.venue}`);
    await expect(row).toContainText("5 min");

    // A second run: its report comes first, its verdict the page's
    // headline, the older one's smaller.
    await nav(page, "rig-test");
    await expect(p.locator(`[data-testid="rigtest-report"][data-id="${id}"]`)).toBeVisible();
    page.once("dialog", (d) => void d.accept());
    await p.getByTestId("rigtest-start").click();
    await expect(p.getByTestId("rigtest-note")).toHaveText(new RegExp(`^started ${RIG.venue}-\\d+$`));
    const id2 = (await p.getByTestId("rigtest-note").textContent())!.replace("started ", "");
    expect(id2).not.toBe(id);
    await expect(p.getByTestId("rigtest-report")).toHaveCount(2, { timeout: RIG.runMs + 30_000 });
    const shown = await p.getByTestId("rigtest-report").evaluateAll((rs) =>
      rs.map((r) => [r.getAttribute("data-id"), parseFloat(getComputedStyle(r.querySelector('[data-testid="rigtest-verdict"]')!).fontSize)]),
    );
    expect(shown.map((r) => r[0])).toEqual([id2, id]);
    expect(shown[0][1] as number).toBeGreaterThan(shown[1][1] as number);
  } finally {
    writeFileSync(RIG.tokenFile, `${RIG.token}\n`);
    await page.request.post(`http://${RIG.at}/_test/reset`);
  }
  expect(msgs).toEqual([]);
});

// The check (#259 step 4): the second button starts it at once, without
// minutes or a confirm (it changes nothing), its report says it is one; a
// rig server from before the checks starts nothing, and the page says so.
test("the rig check: started by its own button, running, its report beside the tests'; an older rig server starts nothing", async ({ page }) => {
  test.setTimeout(90_000);
  const msgs = watchConsole(page);
  const at = `http://${RIG.at}`;
  expect((await page.request.post(`${at}/_test/reset`)).ok()).toBe(true);
  const before = await changes(page);
  const dialogs: string[] = [];
  page.on("dialog", (d) => {
    dialogs.push(d.message());
    void d.dismiss();
  });
  try {
    await page.goto("/#rig-test");
    const p = page.getByTestId("rigtest-page");
    const button = p.getByTestId("rigtest-check");
    await expect(button).toHaveText("Check", { timeout: 30_000 });
    const note = p.getByTestId("rigtest-note");

    // A rig server from before the checks: it must not run a test instead.
    expect((await page.request.post(`${at}/_test/old`)).ok()).toBe(true);
    await button.click();
    await expect(note).toHaveText("not started: the rig server has no check yet");
    await expect(note).toHaveAttribute("data-ok", "false");
    await expect(p.getByTestId("rigtest-running")).toHaveCount(0);
    expect((await page.request.post(`${at}/_test/reset`)).ok()).toBe(true);

    await button.click();
    await expect(note).toHaveText(new RegExp(`^started ${RIG.venue}-\\d+$`));
    const id = (await note.textContent())!.replace("started ", "");
    const run = p.locator(`[data-testid="rigtest-running"][data-id="${id}"]`);
    await expect(run).toContainText("check");
    await expect(run).not.toContainText("min");
    expect(await sent(page)).toEqual([{ auth: true, venue: RIG.venue, kind: "check", minutes: null }]);
    expect(dialogs).toEqual([]);

    const report = p.locator(`[data-testid="rigtest-report"][data-id="${id}"]`);
    await expect(report).toBeVisible({ timeout: RIG.runMs + 30_000 });
    await expect(report).toHaveAttribute("data-verdict", "fail");
    await expect(report.getByTestId("rigtest-summary")).toHaveText("problem in intercom");
    await expect(report.locator(".rt-head")).toContainText(/ · check · took \d+ s$/);
    const first = report.getByTestId("rigtest-step").first();
    await expect(first).toHaveAttribute("data-step", "intercom");
    await expect(first.getByTestId("rigtest-line")).toHaveText(["FAIL: cam2: the intercom does not run (inactive)", "runs: cam3"]);

    // Both starts are in Changes as checks, by the venue.
    const mine = newEntries(before, await changes(page)).filter((e) => e.kind === "rig-test");
    expect(mine.map((e) => [e.what, e.rx_device, e.ok, e.name_asked, e.name_after])).toEqual([
      ["check", RIG.venue, true, null, id],
      ["check", RIG.venue, false, null, null],
    ]);
    await nav(page, "changes");
    const row = page.locator('[data-testid="change-row"][data-kind="rig-test"]').filter({ hasText: `started ${id}` });
    await expect(row).toContainText(`rig check @ ${RIG.venue}`, { timeout: 15_000 });
  } finally {
    await page.request.post(`${at}/_test/reset`);
  }
  expect(msgs).toEqual([]);
});

// "Put the cameras back" (#259 step 4): offered only when the newest check
// found an input of the strih on another camera, confirmed, in Changes, and
// gone once they are back.
test("the cameras put back: offered by a check that found a wrong input, confirmed, reported, logged, then gone", async ({ page }) => {
  test.setTimeout(150_000);
  const msgs = watchConsole(page);
  const at = `http://${RIG.at}`;
  expect((await page.request.post(`${at}/_test/reset`)).ok()).toBe(true);
  const before = await changes(page);
  try {
    await page.goto("/#rig-test");
    const p = page.getByTestId("rigtest-page");
    const note = p.getByTestId("rigtest-note");
    const button = p.getByTestId("rigtest-cameras");
    const started = new RegExp(`^started ${RIG.venue}-\\d+$`);
    const check = async () => {
      await p.getByTestId("rigtest-check").click();
      await expect(note).toHaveText(started);
      const id = (await note.textContent())!.replace("started ", "");
      await expect(p.locator(`[data-testid="rigtest-report"][data-id="${id}"]`)).toBeVisible({ timeout: RIG.runMs + 30_000 });
    };

    // A check that says nothing of the inputs (an older rig server's), and none yet: no button.
    await expect(p.getByTestId("rigtest-check")).toBeVisible({ timeout: 30_000 });
    await expect(button).toHaveCount(0);
    await check();
    await expect(button).toHaveCount(0);

    // A check that ended more than ten minutes ago offers nothing.
    const wrong = {
      input: "JXS cam3 src",
      was: { camera: 5, port: 7000, sender: "10.77.9.65" },
      from: "cam5, port 7000, cam5's sender",
      to: "cam3, port 7003, cam3's sender",
    };
    const say = async (agoS: number) => expect((await page.request.post(`${at}/_test/wrong`, { data: { inputs: [wrong], agoS } })).ok()).toBe(true);
    await say(700);
    await check();
    await expect(button).toHaveCount(0);

    // One input on another camera: the button names it, the confirm from
    // where to where; dismissed it sends nothing.
    await say(0);
    await check();
    await expect(button).toHaveText("Put the cameras back…");
    await expect(button).toHaveAttribute("title", "JXS cam3 src");
    const asked: string[] = [];
    page.once("dialog", (d) => {
      asked.push(d.message());
      void d.dismiss();
    });
    await button.click();
    await expect.poll(() => asked.length).toBe(1);
    expect(asked).toEqual([`Put the cameras back at ${RIG.venue}?\nJXS cam3 src: cam5, port 7000, cam5's sender → cam3, port 7003, cam3's sender`]);
    expect(await sent(page)).toHaveLength(3);

    page.once("dialog", (d) => void d.accept());
    await button.click();
    await expect.poll(async () => (await sent(page)).length).toBe(4);
    expect((await sent(page))[3]).toEqual({ auth: true, venue: RIG.venue, kind: "cameras", minutes: null, inputs: [wrong] });
    await expect(note).toHaveText(started);
    const id = (await note.textContent())!.replace("started ", "");
    const run = p.locator(`[data-testid="rigtest-running"][data-id="${id}"]`);
    await expect(run).toContainText("cameras back");
    await expect(run).not.toContainText("min");
    const report = p.locator(`[data-testid="rigtest-report"][data-id="${id}"]`);
    await expect(report).toHaveAttribute("data-verdict", "pass", { timeout: RIG.runMs + 30_000 });
    await expect(report.getByTestId("rigtest-summary")).toHaveText("all OK");
    await expect(report.locator('[data-step="put back"]').getByTestId("rigtest-line")).toHaveText(["JXS cam3 src: was on cam5, port 7000, cam5's sender; now on cam3, port 7003, cam3's sender"]);
    await expect(button).toHaveCount(0);

    const mine = newEntries(before, await changes(page)).filter((e) => e.kind === "rig-test");
    expect(mine.map((e) => [e.what, e.rx_device, e.ok, e.name_asked])).toEqual([
      ["cameras", RIG.venue, true, `JXS cam3 src: ${wrong.from} → ${wrong.to}`],
      ["check", RIG.venue, true, null],
      ["check", RIG.venue, true, null],
      ["check", RIG.venue, true, null],
    ]);
    await nav(page, "changes");
    const row = page.locator('[data-testid="change-row"][data-kind="rig-test"]').filter({ hasText: `started ${id}` });
    await expect(row).toContainText(`cameras put back @ ${RIG.venue}`, { timeout: 15_000 });
  } finally {
    await page.request.post(`${at}/_test/reset`);
  }
  expect(msgs).toEqual([]);
});

// Who holds the venue (#259): whoever waits
// for the rig sees the holder, why and until when; past that time, or once
// it no longer beats, it is amber; a lease the rig server does not say is
// said, never free.
test("the venue's lease: free, held with its reason and end, amber once overdue or silent, unread never free", async ({ page }) => {
  // Two states are waited for through the page's own read, every 10 s.
  test.setTimeout(60_000);
  const msgs = watchConsole(page);
  const at = `http://${RIG.at}`;
  const say = async (body: object) => expect((await page.request.post(`${at}/_test/lease`, { data: body })).ok()).toBe(true);
  const holders = (list: object[]) => say({ leases: { [RIG.venue]: { holders: list } } });
  const soak = {
    repo: "o/restream",
    run_id: "4711",
    job: "e2e",
    reason: "a 60 min soak",
    acquired_at: "2026-12-20T13:00:00Z",
    expected_release_at: "2026-12-20T14:15:00Z",
    declared_hold_s: 4500,
    overdue: false,
    stale: false,
    resources: ["strih-e2e", "stream-e2e"],
  };
  expect((await page.request.post(`${at}/_test/reset`)).ok()).toBe(true);
  try {
    // Nobody: plain "free", and another venue's holder never shows.
    await page.goto("/#rig-test");
    const lease = page.getByTestId("rigtest-lease");
    await expect(lease).toHaveAttribute("data-state", "free", { timeout: 30_000 });
    await expect(lease).toHaveText("Leasefree");
    const row = lease.getByTestId("rigtest-lease-holder");
    await expect(row).toHaveCount(0);
    const plain = await lease.locator("p").evaluate((e) => getComputedStyle(e).color);

    // Held: who, why, until when (local time) and the part it holds; the
    // page reads it by itself.
    await holders([soak]);
    await expect(lease).toHaveAttribute("data-state", "held", { timeout: 20_000 });
    await expect(row).toHaveCount(1);
    await expect(row).toContainText("restream");
    await expect(row).toContainText("a 60 min soak");
    await expect(row).toContainText("strih-e2e · stream-e2e");
    const until = row.getByTestId("rigtest-lease-until");
    await expect(until).toHaveText(/^until 20\. 12\. 2026 15:15:00$/);
    await expect(row).toHaveAttribute("title", /^o\/restream · e2e · 4711 · since 20\. 12\. 2026 14:00:00$/);
    const color = () => until.evaluate((e) => getComputedStyle(e).color);
    expect(await color()).toBe(plain);
    await expect(lease).not.toContainText("overdue");

    // Past its time: amber, the word said.
    await holders([{ ...soak, overdue: true }]);
    await expect(lease).toHaveAttribute("data-state", "overdue", { timeout: 20_000 });
    await expect(row).toHaveAttribute("data-state", "overdue");
    await expect(row.locator(".chip.warn")).toHaveText("overdue");
    const warn = await page.evaluate(() => {
      const e = document.body.appendChild(document.createElement("i"));
      e.style.color = "var(--warn)";
      const c = getComputedStyle(e).color;
      e.remove();
      return c;
    });
    expect(await color()).toBe(warn);
    expect(warn).not.toBe(plain);

    // Its run died in the middle of its hold: amber at once, and its end,
    // which nobody keeps any more, is gone.
    await holders([{ ...soak, stale: true }]);
    await page.reload();
    await expect(lease).toHaveAttribute("data-state", "silent", { timeout: 30_000 });
    await expect(row.locator(".chip.warn")).toHaveText("no sign of life");
    await expect(row).toContainText("a 60 min soak");
    await expect(row).not.toContainText("until");
    await expect(row).not.toContainText("overdue");

    // Holders that gave no end: one that beats (its rolling time is no end of
    // its own), one whose beats stopped (past that time), and one nobody can
    // read, with and without a beat.
    const rolls = { ...soak, declared_hold_s: null };
    const torn = { repo: null, run_id: null, job: null, reason: null, acquired_at: null, expected_release_at: null, declared_hold_s: null, overdue: false, stale: false, resources: ["resolume-e2e"] };
    await holders([rolls, { ...rolls, overdue: true }, torn, { ...torn, stale: true }]);
    await page.reload();
    await expect(row).toHaveText(
      [
        "restreama 60 min soakno end givenstrih-e2e · stream-e2e",
        "restreama 60 min soakno sign of lifestrih-e2e · stream-e2e",
        "holder not knownno reason saidno end givenresolume-e2e",
        "holder not knownno reason saidno sign of liferesolume-e2e",
      ],
      { timeout: 30_000 },
    );
    expect(await row.evaluateAll((r) => r.map((e) => e.getAttribute("data-state")))).toEqual(["held", "silent", "held", "silent"]);

    // Who comes next, under who has it now: who, why, from when to when (local
    // time) and for which part; another venue's never shows.
    const night = { repo: "o/night", reason: "its release", from: "2026-12-20T21:00:00Z", until: "2026-12-20T23:30:00Z", resources: ["stream-e2e"] };
    const planned = lease.getByTestId("rigtest-lease-next");
    await expect(planned).toHaveCount(0);
    await say({ leases: { [RIG.venue]: { holders: [soak], next: [night, { ...night, repo: "o/later", resources: ["strih-e2e"] }] }, [RIG.other]: { holders: [], next: [{ ...night, repo: "o/far" }] } } });
    await page.reload();
    await expect(planned).toHaveText(
      [
        "nextnightits release20. 12. 2026 22:00:00 – 21. 12. 2026 0:30:00stream-e2e",
        "nextlaterits release20. 12. 2026 22:00:00 – 21. 12. 2026 0:30:00strih-e2e",
      ],
      { timeout: 30_000 },
    );
    await expect(row).toHaveCount(1);
    await expect(lease).toHaveAttribute("data-state", "held");
    expect((await planned.first().boundingBox())!.y).toBeGreaterThan((await row.boundingBox())!.y);
    // Nobody is there yet: the venue is free, and who comes next is said.
    await say({ leases: { [RIG.venue]: { holders: [], next: [night] } } });
    await page.reload();
    await expect(lease).toHaveText("Leasefreenextnightits release20. 12. 2026 22:00:00 – 21. 12. 2026 0:30:00stream-e2e", { timeout: 30_000 });
    await expect(lease).toHaveAttribute("data-state", "free");

    // A rig server that does not say the leases (installed before them), or
    // could not read them: said, never free, the page whole otherwise.
    for (const [body, words] of [
      [{}, "not read: the rig server does not say it"],
      [{ leases_error: "the rig server could not read the lease" }, "not read: the rig server could not read the lease"],
    ] as const) {
      await say(body);
      await page.reload();
      await expect(lease).toHaveAttribute("data-state", "unread", { timeout: 30_000 });
      await expect(lease).toHaveText(`Lease${words}`);
      await expect(row).toHaveCount(0);
      await expect(page.getByTestId("rigtest-start")).toBeEnabled();
      await expect(page.getByTestId("rigtest-no-report")).toBeVisible();
      await expect(page.getByTestId("rigtest-error")).toHaveCount(0);
    }
  } finally {
    await page.request.post(`${at}/_test/reset`);
  }
  expect(msgs).toEqual([]);
});
