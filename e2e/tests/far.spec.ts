import { test, expect, type ConsoleMessage } from "@playwright/test";
import { spawn } from "node:child_process";
import { resolve } from "node:path";
import { FAR, nav, root } from "../env";

// A far sender's bridge (#190): the server hosts it as a process of its
// own (`e2e/far-ctl.sh` stands in for systemd), started and stopped from
// the Network page; a far sender's tone (`examples/far_send`) plays into
// its Dante device and hears the bridge's Dante name (#217); a lossy
// stream warns.
const SEND = resolve(root, "target/debug/examples/far_send");

// Resolves with what the sender printed once it has ended: `more` is a
// drop (`10`) or a stall (`"stall", 800`).
function send(seconds: number, ...more: (string | number)[]): Promise<string> {
  const args = [`${FAR.senderIp}:0`, FAR.stream, String(seconds), ...more.map(String)];
  return new Promise((ok, fail) => {
    const c = spawn(SEND, args, { stdio: ["ignore", "pipe", "pipe"] });
    let [out, err] = ["", ""];
    c.stdout.on("data", (d: Buffer) => (out += d.toString()));
    c.stderr.on("data", (d: Buffer) => (err += d.toString()));
    c.once("error", fail);
    // "close": the process ended and its output is all read.
    c.once("close", (code) => (code === 0 ? ok(out) : fail(new Error(`far_send exited with ${code}: ${err.trim()}`))));
  });
}

test("a far sender's bridge starts, plays, warns on loss and stops from the Network page", async ({ page }) => {
  test.setTimeout(270_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  page.on("dialog", (d) => d.accept());
  const far = async () => (await (await page.request.get("/api/far")).json()).bridges[0];
  const devices = async () => (await (await page.request.get("/api/devices")).json()).devices.map((d: any) => d.name);
  const changes = async () => (await (await page.request.get("/api/changes")).json()) as any[];

  await page.goto("/");
  await nav(page, "network");
  const part = page.locator('[data-testid="part"][data-part="far"]');
  await expect(part.locator("h2")).toHaveText("Far senders");
  const row = part.locator(`[data-testid="far-row"][data-sender="${FAR.sender}"]`);
  try {
    // Not running yet: the part is in trouble, the row offers Start.
    await expect(row.getByTestId("far-state")).toHaveText("not running", { timeout: 15_000 });
    await expect(page.locator('[data-testid="part-chip"][data-part="far"]')).toHaveAttribute("data-state", "bad");
    await expect(row.getByTestId("far-sender")).toHaveAttribute("title", `dsend --bridge ${FAR.stream}`);

    await row.getByTestId("far-start").click();
    await expect(part.getByTestId("far-note")).toHaveText(`${FAR.device}: started`);
    await expect(row.getByTestId("far-state")).toHaveText("waiting for the sender", { timeout: 15_000 });
    // A Dante device of its own on the network.
    await expect.poll(devices, { timeout: 60_000, intervals: [2_000] }).toContain(FAR.device);

    // The sender's tone plays through the far buffer: variable since
    // dstack v0.6.286 (#249), 300 ms on a calm path.
    const playing = send(12);
    await expect(row.getByTestId("far-state")).toHaveText("playing", { timeout: 15_000 });
    await expect(row.getByTestId("far-buffer")).toHaveText(/^\d+ \/ 300 ms$/);
    const b = await far();
    expect(b.playing).toBe(true);
    expect(b.total.received).toBeGreaterThan(0);
    // The bridge told its sender its Dante name (dstack v0.6.266, #217):
    // what dsend's far status and dtray show.
    expect(await playing).toContain(`dante name: ${FAR.device}\n`);

    // A stall (#249, dstack v0.6.286): the sender keeps its datagrams for
    // 800 ms, then sends them at once, as the choir Wi-Fi does, and answers
    // the NACKs of any the burst lost (as dsend does). The bridge waits (a
    // hold), grows its buffer and conceals nothing. Since v0.6.287 a
    // sender that stops is an end, not a stall (dstack issue 543): the
    // calm stream above left the buffer at 300 ms, so this one starts
    // there. Read while the stream still plays.
    await expect(row.getByTestId("far-state")).toHaveText("waiting for the sender", { timeout: 15_000 });
    const before = (await far()).total;
    let ended = false;
    const stalled = send(12, "stall", 800).then((o) => ((ended = true), o));
    // The stall starts at 4 s: its hold comes well before the run's end.
    await expect.poll(async () => (await far()).total.holds - before.holds, { timeout: 8_000 }).toBeGreaterThan(0);
    await expect(row.getByTestId("far-state")).toContainText("held", { timeout: 5_000 });
    // The row names the minute's holds as the bridge counts them. Every
    // pause past the buffer is one (dstack-far `receive.rs`: the sender
    // back after a stall): a runner that also stalls the sender once more
    // counts two (main CI run 49745650004: "0 / 0 / 0 / 0 · 2 held", nothing
    // late or concealed), so the count is the bridge's, never a fixed 1.
    await expect
      .poll(async () => {
        const held = (await far()).minute.holds;
        const cell = (await row.getByTestId("far-minute").textContent()) ?? "";
        return held > 0 && cell.includes(`· ${held} held`);
      }, { timeout: 15_000 })
      .toBe(true);
    // The burst plays out of the grown buffer (800 ms) before it is read.
    await page.waitForTimeout(2_500);
    const mid = await far();
    expect(ended).toBe(false);
    expect(mid.playing).toBe(true);
    expect(mid.buffer_ms).toBeGreaterThan(300);
    expect(mid.total.concealed - before.concealed).toBe(0);
    expect(await stalled).toMatch(/^kept: [1-9]\d*, resent: \d+$/m);

    // A stream that loses packets no resend brings: concealed, a warning.
    const lossy = send(12, 10);
    await expect(row).toHaveAttribute("data-state", "warn", { timeout: 15_000 });
    await expect(row.getByTestId("far-state")).toContainText("concealed");
    await expect(page.locator('[data-testid="part-chip"][data-part="far"]')).toHaveAttribute("data-state", "warn");
    expect((await far()).minute.concealed).toBeGreaterThan(0);
    // The bridge asks a packet that never comes again, each time waiting
    // twice as long, at most its buffer / 16 (dstack v0.6.285/286, #243):
    // about 18 asks over a buffer the stall above grew (this stream starts
    // at the buffer the last one learned, 0.8 to 1.5 s), not every 15 ms
    // (50 to 100 asks, a resend flood on the choir Wi-Fi; 70 measured on
    // v0.6.284). A busy runner only asks later, so fewer. At least 12: a
    // pin that asks much less (e.g. no cap, ~7) fails here too.
    const said = await lossy;
    const m = said.match(/^dropped: (\d+), asked: (\d+)$/m);
    expect(m, said).not.toBeNull();
    const [dropped, asked] = [Number(m![1]), Number(m![2])];
    expect(dropped).toBeGreaterThan(0);
    expect(asked / dropped).toBeGreaterThanOrEqual(12);
    expect(asked / dropped).toBeLessThanOrEqual(20);

    // Stopped from the page: not running at once (its status file goes).
    await row.getByTestId("far-stop").click();
    await expect(part.getByTestId("far-note")).toHaveText(`${FAR.device}: stopped`);
    await expect(row.getByTestId("far-state")).toHaveText("not running", { timeout: 15_000 });
    await expect(row.getByTestId("far-start")).toBeVisible();

    // Both changes are logged, by whom and how they went.
    const logged = (await changes()).filter((e: any) => e.kind === "far-bridge" && e.rx_device === FAR.device);
    expect(logged.map((e: any) => [e.what, e.ok])).toEqual(expect.arrayContaining([["start", true], ["stop", true]]));
  } finally {
    await page.request.post("/api/far", { data: { sender: FAR.sender, action: "stop" } });
    // Off the list, then forgotten, so later specs see no extra box.
    await expect.poll(devices, { timeout: 120_000, intervals: [2_000] }).not.toContain(FAR.device);
    await page.request.post("/api/forget", { data: { device: FAR.device } });
  }
  expect(msgs).toEqual([]);
});
