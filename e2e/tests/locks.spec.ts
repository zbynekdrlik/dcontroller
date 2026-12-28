import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { LOCKS, nav, newEntries } from "../env";

// Who works in a set of the hall (#406, owner 28.12.2026: "mal byt nejaky
// zamok co manazuje mcontrol"): a program takes a lock over HTTP, the
// sound engineer's press takes it from it at once and holds it with no
// end, and a program gets it only when it was given back.
type Lock = { id: string; state: string; holder: { who: string; since: number | null; until: number | null } | null; leaving: { who: string } | null };
type Entry = { kind: string; what: string; rx_label: string; message: string; ok: boolean };

const locks = async (page: Page): Promise<Lock[]> => (await (await page.request.get("/api/locks")).json()).locks;
const band = async (page: Page) => (await locks(page)).find((l) => l.id === LOCKS.band)!;
const take = (page: Page, ids: string[]) =>
  page.request.post("/api/locks/take", { data: { locks: ids, who: "zbynekdrlik/dasio", reason: "driver 1.0.23", minutes: 30 } });
const changes = async (page: Page): Promise<Entry[]> => (await page.request.get("/api/changes")).json();

test("the sound engineer takes a set from a program, no program gets it, and it is given back; each press confirmed and logged", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const pressed: string[] = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/locks/person")) pressed.push(r.postData() ?? "");
  });
  const before = await changes(page);
  let lease = "";
  try {
    await page.goto("/#map");
    await expect(page.getByTestId("map")).toBeVisible({ timeout: 30_000 });
    await nav(page, "events");
    const row = (id: string) => page.locator(`[data-testid="lock"][data-lock="${id}"]`);
    await expect(page.getByTestId("lock")).toHaveCount(2);
    await expect(row(LOCKS.band)).toHaveAttribute("data-state", "free");
    await expect(row(LOCKS.band)).toContainText("Band Ableton");

    // A program takes both; the page shows it by itself.
    const got = await take(page, [LOCKS.band, LOCKS.master]);
    expect(got.status()).toBe(200);
    lease = (await got.json()).lease;
    await expect(row(LOCKS.band)).toHaveAttribute("data-state", "program", { timeout: 15_000 });
    await expect(row(LOCKS.band).getByTestId("lock-who")).toHaveText("zbynekdrlik/dasio");
    await expect(row(LOCKS.band).getByTestId("lock-times")).toHaveText(/^driver 1\.0\.23 · since (\d+\.\d+\. )?\d\d:\d\d, until (\d+\.\d+\. )?\d\d:\d\d/);

    // A dismissed confirm sends nothing.
    page.once("dialog", (d) => void d.dismiss());
    await row(LOCKS.band).getByTestId("lock-take").click();
    expect(pressed).toEqual([]);
    expect((await band(page)).state).toBe("program");
    let asked = "";
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await row(LOCKS.band).getByTestId("lock-take").click();
    await expect(row(LOCKS.band)).toHaveAttribute("data-state", "person");
    expect(asked).toBe("Band Ableton: take it from zbynekdrlik/dasio (driver 1.0.23)?");
    await expect(row(LOCKS.band).getByTestId("lock-who")).toHaveText("sound engineer");
    await expect(row(LOCKS.band).getByTestId("lock-times")).toHaveText(/zbynekdrlik\/dasio still there$/);
    // The other set is not theirs.
    await expect(row(LOCKS.master)).toHaveAttribute("data-state", "program");

    // The program leaves; no program gets the engineer's set.
    expect(await (await page.request.post("/api/locks/give", { data: { lease } })).json()).toEqual({ given: true });
    await expect(row(LOCKS.band).getByTestId("lock-times")).toHaveText(/^since (\d+\.\d+\. )?\d\d:\d\d$/, { timeout: 15_000 });
    const no = await take(page, [LOCKS.master, LOCKS.band]);
    expect(no.status()).toBe(409);
    expect((await no.json()).why).toBe("Band Ableton is held by sound engineer: dcontroller");
    const held = await locks(page);
    expect(held.map((l) => l.state)).toEqual(["person", "free"]);
    expect(held[0].holder!.until).toBeNull();

    // A press that saw another hold ends nobody's (a 409 the browser logs
    // itself: asked of the server alone).
    const behind = await page.request.post("/api/locks/person", { data: { lock: LOCKS.band, held: false, who: "owner", by: "e2e", since: 5 } });
    expect([behind.status(), await behind.text()]).toEqual([409, "not given back: sound engineer has it by now"]);
    expect((await band(page)).state).toBe("person");

    // It is still theirs after the page is loaded again; then given back.
    await page.reload();
    await expect(row(LOCKS.band)).toHaveAttribute("data-state", "person", { timeout: 30_000 });
    page.once("dialog", (d) => void d.accept());
    await row(LOCKS.band).getByTestId("lock-give").click();
    await expect(row(LOCKS.band)).toHaveAttribute("data-state", "free");
    expect((await band(page)).state).toBe("free");

    const mine = newEntries(before, await changes(page)).filter((e) => e.kind === "lock");
    expect(mine.map((e) => [e.what, e.rx_label, e.message, e.ok])).toEqual([
      ["person-back", "Band Ableton", "sound engineer gave it back (dcontroller)", true],
      ["person-back", "Band Ableton", "not given back: sound engineer has it by now", false],
      ["give", "Master Ableton", "zbynekdrlik/dasio gave it back", true],
      ["give", "Band Ableton", "zbynekdrlik/dasio gave it back", true],
      ["person", "Band Ableton", "sound engineer works here (dcontroller)", true],
      ["take", "Master Ableton", "zbynekdrlik/dasio for 30 min: driver 1.0.23", true],
      ["take", "Band Ableton", "zbynekdrlik/dasio for 30 min: driver 1.0.23", true],
    ]);
    await nav(page, "changes");
    const back = page.locator('[data-testid="change-row"][data-kind="lock"]').first();
    await expect(back).toContainText("Band Ableton given back");
    await expect(back.locator("td").nth(3)).toHaveText("sound engineer");
    await expect(back.locator("td").nth(5)).toHaveText("free");
  } finally {
    const left = await band(page);
    if (left.state === "person") {
      await page.request.post("/api/locks/person", { data: { lock: LOCKS.band, held: false, who: "sound engineer", by: "clean-up", since: left.holder!.since } });
    }
    if (lease) await page.request.post("/api/locks/give", { data: { lease } });
  }
  expect(msgs).toEqual([]);
});
