import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { nav, newEntries } from "../env";

// The plan of the venue's events (#386, owner 26.12.2026: "ty mas udrizavat
// info pre projekty kedy su eventy"): what is on every Sunday, one Sunday
// moved or taken off, another date; each change confirmed and in Changes;
// `GET /api/events` says to any project when the work on the rig stops.
type Times = { from: string; to: string; name: string };
type Plan = {
  stop: boolean;
  running: (Times & { day: string }) | null;
  next: (Times & { day: string; start: number; end: number }) | null;
  upcoming: { day: string; weekday: string; events: Times[]; own: boolean }[];
  plan: { slot: string; events: Times[] }[];
};
type Entry = { kind: string; what: string; rx_label: string; name_before: string | null; name_after: string | null; ok: boolean };

const plan = async (page: Page): Promise<Plan> => (await page.request.get("/api/events")).json();
const put = (page: Page, slot: string, events: Times[] | null) => page.request.post("/api/events", { data: { slot, events } });
const changes = async (page: Page): Promise<Entry[]> => (await page.request.get("/api/changes")).json();

test("the plan of events: every Sunday, one moved, one taken off and given back, another day; each confirmed and logged", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const posted: string[] = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/events") && r.method() === "POST") posted.push(r.postData() ?? "");
  });
  const before = await changes(page);
  try {
    await page.goto("/#map");
    await expect(page.getByTestId("map")).toBeVisible({ timeout: 30_000 });
    await nav(page, "events");
    await expect(page).toHaveURL(/#events$/);
    await expect(page.locator(".page-head h1")).toHaveText("Events");
    await expect(page.getByTestId("events-next")).toHaveText("No event planned");
    await expect(page.getByTestId("events-none")).toBeVisible();
    await expect(page.getByTestId("events-day")).toHaveCount(0);

    // Every Sunday.
    await page.locator('[data-testid="events-weekday"][data-value="sunday"]').click();
    const edit = page.getByTestId("events-edit");
    await expect(edit).toHaveAttribute("data-day", "sunday");
    await edit.getByTestId("events-name").fill("Sunday service");
    await edit.getByTestId("events-to").fill("13:30");
    // A dismissed confirm sends nothing and keeps the editor.
    page.once("dialog", (d) => void d.dismiss());
    await edit.getByTestId("events-save").click();
    await expect(edit.getByTestId("events-name")).toHaveValue("Sunday service");
    expect(posted).toEqual([]);
    let asked = "";
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await edit.getByTestId("events-save").click();
    await expect(edit).toHaveCount(0);
    expect(asked).toBe("Every Sunday: 08:00–13:30 Sunday service?");
    await expect(page.getByTestId("events-note")).toHaveText("Every Sunday: 08:00–13:30 Sunday service");
    const days = page.getByTestId("events-day");
    await expect(days).toHaveCount(8);
    await expect(page.getByTestId("events-week")).toHaveCount(1);
    await expect(page.locator('[data-testid="events-weekday"][data-value="sunday"]')).toBeDisabled();
    const sundays = (await plan(page)).upcoming;
    expect(sundays.every((d) => d.weekday === "sunday" && !d.own)).toBe(true);
    const [second, third] = [sundays[1].day, sundays[2].day];

    // One Sunday starts later.
    const day = (d: string) => page.locator(`[data-testid="events-day"][data-day="${d}"]`);
    await day(second).getByTestId("events-change").click();
    await expect(edit.getByTestId("events-name")).toHaveValue("Sunday service");
    await edit.getByTestId("events-from").fill("10:00");
    page.once("dialog", (d) => void d.accept());
    await edit.getByTestId("events-save").click();
    await expect(day(second).getByTestId("events-times")).toHaveText("10:00–13:30 Sunday service");
    await expect(day(second)).toHaveAttribute("data-own", "true");

    // What is being edited stays while another day is changed; opened
    // again it shows the day's own times, not those typed before.
    await day(second).getByTestId("events-change").click();
    await edit.getByTestId("events-from").fill("11:11");

    // The next one is taken off, and given back.
    page.once("dialog", (d) => void d.accept());
    await day(third).getByTestId("events-off").click();
    await expect(day(third).getByTestId("events-times")).toHaveText("no event");
    expect((await plan(page)).upcoming.find((d) => d.day === third)!.events).toEqual([]);
    page.once("dialog", (d) => void d.accept());
    await day(third).getByTestId("events-back").click();
    await expect(day(third).getByTestId("events-times")).toHaveText("08:00–13:30 Sunday service");
    await expect(day(third).getByTestId("events-back")).toHaveCount(0);

    await expect(edit).toHaveAttribute("data-day", second);
    await expect(edit.getByTestId("events-from")).toHaveValue("11:11");
    await day(second).getByTestId("events-change").click();
    await expect(edit.getByTestId("events-from")).toHaveValue("10:00");

    // A day far ahead is listed, and opens with its events when picked.
    const far = new Date(Date.parse(`${second}T12:00:00Z`) + 200 * 86_400_000).toISOString().slice(0, 10);
    expect((await put(page, far, [{ from: "09:00", to: "12:00", name: "far" }])).status()).toBe(200);
    await page.getByTestId("events-date").fill(second);
    await page.getByTestId("events-cancel").click();
    await expect(edit).toHaveCount(0);
    await page.getByTestId("events-date").fill(second);
    await expect(edit.getByTestId("events-from")).toHaveValue("10:00");

    // Another day, by its date, with two events.
    const other = new Date(Date.parse(`${second}T12:00:00Z`) + 3 * 86_400_000).toISOString().slice(0, 10);
    await page.getByTestId("events-date").fill(other);
    await expect(edit).toHaveAttribute("data-day", other);
    await edit.getByTestId("events-more").click();
    await expect(edit.getByTestId("events-edit-line")).toHaveCount(2);
    const last = edit.getByTestId("events-edit-line").nth(1);
    await last.getByTestId("events-from").fill("18:00");
    await last.getByTestId("events-to").fill("01:00");
    page.once("dialog", (d) => void d.accept());
    await edit.getByTestId("events-save").click();
    await expect(day(other).getByTestId("events-times")).toHaveText("08:00–13:00, 18:00–01:00");
    await expect(days).toHaveCount(10);
    await expect(day(far).getByTestId("events-times")).toHaveText("09:00–12:00 far");
    page.once("dialog", (d) => void d.accept());
    await day(far).getByTestId("events-back").click();
    await expect(day(far)).toHaveCount(0);

    // A refusal says why and keeps the editor (the answer is a 400, which
    // the browser logs itself: asked of the server alone).
    expect((await put(page, "2020-01-05", [])).status()).toBe(400);
    expect((await put(page, "sunday", [{ from: "8", to: "13:00", name: "" }])).status()).toBe(400);

    const mine = newEntries(before, await changes(page)).filter((e) => e.kind === "event");
    expect(mine.map((e) => [e.rx_label, e.name_before, e.name_after, e.ok])).toEqual([
      [far, "09:00–12:00 far", "as every week", true],
      [other, "as every week", "08:00–13:00, 18:00–01:00", true],
      [far, "as every week", "09:00–12:00 far", true],
      [third, "no event", "as every week", true],
      [third, "as every week", "no event", true],
      [second, "as every week", "10:00–13:30 Sunday service", true],
      ["sunday", "no event", "08:00–13:30 Sunday service", true],
    ]);
    await page.goto("/#changes");
    await expect(page.getByText("events of sunday").first()).toBeVisible();
  } finally {
    for (const s of (await plan(page)).plan) await put(page, s.slot, null);
  }
  expect(msgs).toEqual([]);
});

test("while an event runs the plan says stop, the page says so and the event set is due", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  const clock = (ms: number) => new Intl.DateTimeFormat("sv-SE", { timeZone: "Europe/Bratislava", dateStyle: "short", timeStyle: "short" }).format(ms).split(" ");
  const due = async () => (await (await page.request.get("/api/readiness")).json()).due as boolean;
  // From a minute ago (or midnight) for an hour, over midnight too.
  const [today, now] = clock(Date.now());
  const [day, minute] = clock(Date.now() - 60_000);
  const from = day === today ? minute : "00:00";
  const [, to] = clock(Date.now() + 3_600_000);
  expect(await due()).toBe(false);
  try {
    expect((await put(page, today, [{ from, to, name: "now" }])).status()).toBe(200);
    const p = await plan(page);
    expect([p.stop, p.running?.name], `${today} ${now}`).toEqual([true, "now"]);
    expect(await due()).toBe(true);
    await page.goto("/#events");
    await expect(page.getByTestId("events-head")).toHaveAttribute("data-stop", "true");
    await expect(page.getByTestId("events-next")).toHaveText(`Runs until ${to}`);
    await expect(page.getByTestId("events-stop")).toBeVisible();
  } finally {
    await put(page, today, null);
  }
  expect((await plan(page)).stop).toBe(false);
  expect(await due()).toBe(false);
  expect(msgs).toEqual([]);
});

test("a read answered while a change is under way never takes it back, and a new version waits for what is being edited", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  await page.clock.install();
  let newer = false;
  await page.route("**/api/version", async (r) => (newer ? r.fulfill({ contentType: "text/plain", body: "v99.0.0 (abcdef0)" }) : r.continue()));
  // The change reaches the server only after a read that began after it.
  let go: () => void = () => {};
  const read = new Promise<void>((done) => (go = done));
  await page.route("**/api/events", async (r) => {
    if (r.request().method() === "POST") await read;
    await r.continue();
  });
  try {
    await page.goto("/#events");
    await expect(page.getByTestId("events-none")).toBeVisible({ timeout: 30_000 });
    await page.locator('[data-testid="events-weekday"][data-value="friday"]').click();
    page.once("dialog", (d) => void d.accept());
    await page.getByTestId("events-save").click();
    const old = page.waitForResponse((r) => r.url().endsWith("/api/events") && r.request().method() === "GET");
    await page.clock.runFor(31_000);
    await old;
    go();
    await expect(page.getByTestId("events-week")).toHaveCount(1);
    await expect(page.getByTestId("events-day")).toHaveCount(8);

    await page.getByTestId("events-week").getByTestId("events-change").click();
    await page.getByTestId("events-from").fill("07:07");
    newer = true;
    const asked = page.waitForResponse("**/api/version");
    await page.clock.runFor(16_000);
    await asked;
    await page.waitForTimeout(1_000); // a reload would have begun
    await expect(page.getByTestId("events-from")).toHaveValue("07:07");
    const again = page.waitForEvent("load");
    await page.getByTestId("events-cancel").click();
    await page.clock.runFor(16_000);
    newer = false;
    await again;
    await expect(page.getByTestId("events-week")).toHaveCount(1);
  } finally {
    await put(page, "friday", null);
  }
  expect(msgs).toEqual([]);
});
