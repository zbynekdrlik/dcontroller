import type { FullConfig } from "@playwright/test";
import { spawn, type ChildProcess } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { createServer, type Server } from "node:http";
import { createSocket, type Socket } from "node:dgram";
import { DSYNC, EVENT, INTERCOM, NAMES, NOSETTINGS, PIN, QUALITY, RIG, SERVICE, VDISPLAY, VIDEO, run, root, routed } from "./env";
import { startSwitches } from "./fake-switch";

// The venue's DNS (#345), on loopback (`isolated.sh`'s resolv.conf): the
// test device's address has two names, its own last; both lead back to it.
// Everything else has none.
function startDns(): Promise<Socket> {
  const labels = (n: string) => Buffer.concat([...n.split(".").map((l) => Buffer.from([l.length, ...Buffer.from(l)])), Buffer.from([0])]);
  const ptr = `${routed.ip.split(".").reverse().join(".")}.in-addr.arpa`;
  return new Promise((ok, fail) => {
    const sock = createSocket("udp4");
    sock.on("message", (ask, from) => {
      const words: string[] = [];
      let at = 12;
      while (ask[at] > 0) {
        words.push(ask.subarray(at + 1, at + 1 + ask[at]).toString());
        at += ask[at] + 1;
      }
      const question = ask.subarray(12, at + 5);
      const name = words.join(".").toLowerCase();
      const type = ask.readUInt16BE(at + 1);
      const ours = name === ptr || name === NAMES.host || name === NAMES.other;
      const data =
        type === 12 && name === ptr ? [labels(NAMES.other), labels(NAMES.host)] : type === 1 && ours && name !== ptr ? [Buffer.from(routed.ip.split(".").map(Number))] : [];
      const head = Buffer.alloc(12);
      ask.copy(head, 0, 0, 2);
      // An answer, recursion as asked; NXDOMAIN for a name not ours.
      head.writeUInt16BE(0x8180 | (ours ? 0 : 3), 2);
      head.writeUInt16BE(1, 4);
      head.writeUInt16BE(data.length, 6);
      const answers = data.map((d) => {
        const r = Buffer.from([0xc0, 12, 0, type, 0, 1, 0, 0, 0, 0, 0, 0]);
        r.writeUInt16BE(d.length, 10);
        return Buffer.concat([r, d]);
      });
      sock.send(Buffer.concat([head, question, ...answers]), from.port, from.address);
    });
    sock.once("error", fail);
    sock.bind(53, "127.0.0.1", () => ok(sock));
  });
}

// The rig's pin file (#277), in the shape of camera-box's `*-release.pin`.
function startPin(): Promise<Server> {
  const [host, port] = PIN.at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      if (req.url !== PIN.path) {
        res.writeHead(404).end();
        return;
      }
      res.writeHead(200, { "content-type": "text/plain" });
      res.end(`# a stand-in pin\nE2E_RELEASE_TAG=v1.0.0\n${PIN.key}=v${PIN.version}\n`);
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// dev1's rig server (#259 step 3), as its contract says (`RIG` in env.ts):
// a start with the box's token runs for `RIG.runMs`, then leaves its report
// (verdict fail, its readiness step naming two machines off); one of a
// venue at a time. A check (`kind`, no minutes) runs the same way and leaves
// a check's report. `/_test/old` makes it a rig server from before the
// checks: it reads no kind. Another venue's report and holder are always listed.
function startRig(): Promise<Server> {
  type Run = { id: string; venue: string; kind?: string; minutes: number; started: string };
  const other = {
    id: `${RIG.other}-1`,
    venue: RIG.other,
    minutes: 10,
    started: "2026-12-18T17:00:00Z",
    ended: "2026-12-18T17:10:30Z",
    verdict: "pass",
    steps: [{ step: "grade", ok: true, lines: ["every link ok under load"] }],
  };
  let running: Run[] = [];
  let runs: object[] = [];
  let starts: object[] = [];
  const held = {
    leases: {
      [RIG.venue]: { holders: [] },
      [RIG.other]: { holders: [{ repo: "o/far", reason: "another venue's", overdue: true, resources: ["strih-far"] }] },
    },
  };
  let lease: object = held;
  let n = 0;
  let old = false;
  type Wrong = { input: string; from: string; to: string };
  let wrong: Wrong[] | undefined;
  let agoS = 0;
  const timers = new Set<NodeJS.Timeout>();
  const back = (r: Run) => {
    const lines = (wrong ?? []).map((w) => `${w.input}: was on ${w.from}; now on ${w.to}`);
    wrong = [];
    return {
      ...r,
      ended: new Date().toISOString(),
      verdict: "pass",
      wrong_inputs: wrong,
      steps: [
        { step: "lease", ok: true, lines: [`the lease of strih-${r.venue} taken`] },
        { step: "put back", ok: true, lines },
      ],
    };
  };
  const checked = (r: Run) => ({
    ...r,
    ...(wrong === undefined ? {} : { wrong_inputs: wrong }),
    ended: new Date(Date.now() - agoS * 1000).toISOString(),
    verdict: "fail",
    steps: [
      { step: "readiness", ok: true, lines: ["all 2 ready (2 reads): resolume, stage display"] },
      { step: "cameras", ok: true, lines: ["cam2: 1920x1080, 59.99 pictures a second, not black"] },
      { step: "intercom", ok: false, lines: ["FAIL: cam2: the intercom does not run (inactive)", "runs: cam3"] },
    ],
  });
  const report = (r: Run) => ({
    ...r,
    ended: new Date().toISOString(),
    verdict: "fail",
    steps: [
      { step: "lease", ok: true, lines: [`held ${r.venue}-cams, strih-${r.venue}, stream-${r.venue}`] },
      { step: "readiness", ok: false, lines: ["resolume off: not answering", "stage display off: switched off"] },
      { step: "clean-up", ok: true, lines: ["lease released"] },
    ],
  });
  const [host, port] = RIG.at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      const send = (code: number, body: object) => {
        res.writeHead(code, { "content-type": "application/json" });
        res.end(JSON.stringify(body));
      };
      let raw = "";
      req.on("data", (c: Buffer) => (raw += c.toString()));
      req.on("end", () => {
        const at = `${req.method} ${req.url}`;
        if (at === "POST /rig-test/start") {
          const auth = req.headers.authorization === `Bearer ${RIG.token}`;
          let asked: { venue?: unknown; kind?: unknown; minutes?: unknown; inputs?: unknown } = {};
          try {
            asked = JSON.parse(raw);
          } catch {
            asked = {};
          }
          starts.push({ auth, venue: asked.venue ?? null, kind: asked.kind ?? null, minutes: asked.minutes ?? null, ...(asked.inputs === undefined ? {} : { inputs: asked.inputs }) });
          if (!auth) return send(401, { error: "no valid token" });
          const { venue } = asked;
          const check = (asked.kind === "check" || asked.kind === "cameras") && !old;
          const minutes = check ? 0 : asked.minutes;
          if (check && asked.minutes !== undefined) return send(400, { error: "a check takes no minutes" });
          if (typeof venue !== "string") return send(400, { error: "venue must be one of: e2e" });
          if (typeof minutes !== "number" || !Number.isInteger(minutes) || (!check && (minutes < 1 || minutes > 30)))
            return send(400, { error: "minutes must be a whole number from 1 to 30" });
          const busy = running.find((r) => r.venue === venue);
          if (busy) return send(409, { error: `a rig test of ${venue} runs already (${busy.id})` });
          n += 1;
          const r: Run = { id: `${venue}-${n}`, venue, ...(old ? {} : { kind: check ? String(asked.kind) : "test" }), minutes, started: new Date().toISOString() };
          running.push(r);
          const t = setTimeout(() => {
            timers.delete(t);
            running = running.filter((x) => x !== r);
            runs.unshift((r.kind === "cameras" ? back : check ? checked : report)(r));
          }, RIG.runMs);
          t.unref();
          timers.add(t);
          send(202, { id: r.id });
        } else if (at === "GET /rig-test.json") {
          // As dev1's rig server: a running test's partial report is listed
          // too, verdict null and no end (review of PR #296).
          const partial = running.map((r) => ({ ...r, ended: null, verdict: null, steps: [{ step: "lease", ok: true, lines: [] }] }));
          send(200, { running, runs: [...partial, ...runs, other], ...lease });
        }
        else if (at === "POST /_test/lease") {
          lease = JSON.parse(raw) as object;
          send(200, {});
        }
        else if (at === "POST /_test/old") {
          old = true;
          send(200, {});
        }
        else if (at === "POST /_test/wrong") {
          ({ inputs: wrong, agoS } = JSON.parse(raw) as { inputs: Wrong[]; agoS: number });
          send(200, {});
        }
        else if (at === "GET /_test/starts") send(200, starts);
        else if (at === "POST /_test/reset") {
          for (const t of timers) clearTimeout(t);
          timers.clear();
          running = [];
          runs = [];
          starts = [];
          lease = held;
          old = false;
          wrong = undefined;
          agoS = 0;
          send(200, {});
        } else send(404, { error: "not found" });
      });
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// The stand-in dsync service node: its status, as dsync's contract names
// the fields (the ones it says are no health, `offset_ns` and `settled`,
// included: the server must not read them). `schema` is the contract's
// version: absent on an older dsync, 2 on one this mcontrol does not read.
// A spec can make it lose its lock and get it back (`GET /lock?locked=0`,
// `?locked=1`), for the alarm a lost lock raises on every page (#124).
// camera-box's node list and its two nodes (#124 phase 1), as its draft
// contract names the fields (camera-box#1540). The OBS node's input loses
// one frame per read from its fourth read on; the cambox loses one frame
// per read at its own capture from its fourth read on. The OBS node's JPEG
// XS records carry their quality (#245, camera-box issue 1589): its input
// `warn` (25 fps, one problem), its program output `ok`; the cambox's JPEG
// XS output its bpp alone, as camera-box 1.8.19 serves it.
function startVideo(): Promise<Server[]> {
  const listen = (at: string, answer: (url: string) => object | null): Promise<Server> => {
    const [host, port] = at.split(":");
    return new Promise((ok, fail) => {
      const server = createServer((req, res) => {
        const body = answer(req.url ?? "");
        if (body === null) {
          res.writeHead(404).end();
          return;
        }
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify(body));
      });
      server.once("error", fail);
      server.listen(Number(port), host, () => ok(server));
    });
  };
  let reads = 0;
  const at = (s: number) => new Date(Math.floor(Date.now() / 1000 + s) * 1000).toISOString().replace(".000", "");
  // Beside the pictures the stand-in loses from its fourth read on.
  const lossAt = at(40);
  const otherAt = at(41);
  const since = at(-600);
  let camReads = 0;
  // The OBS box is a rig service too, on the node's own port (#259: strih-snv
  // on 20.12.2026, its OBS's real answer, on the suite's machine). Only a
  // machine service that lists it makes the server ask it; `GET
  // /_test/obs?problem=<words>` gives it a problem, without words none;
  // `?dead=1` and it answers no status (its node's video read still does).
  const obs = JSON.parse(readFileSync(resolve(__dirname, "fixtures/rig-status-2026-12-20/strih-snv-obs.json"), "utf8"));
  let problem: string | null = null;
  // The frames its camera input received: `GET /_test/still?on=1` makes
  // them stand still (a frozen input keeps answering with the same count,
  // #259), `on=0` lets them go on.
  let still = false;
  let received = 0;
  let dead = false;
  const list = listen(VIDEO.list, (url) =>
    url === "/video-nodes.json"
      ? {
          schema: 1,
          venue: "e2e",
          nodes: [
            { name: VIDEO.cam, kind: "cambox", url: `http://${VIDEO.nodes}/cam.json` },
            { name: VIDEO.obs, kind: "obs", url: `http://${VIDEO.nodes}/obs.json` },
          ],
        }
      : null,
  );
  const nodes = listen(VIDEO.nodes, (url) => {
    if (url === "/api/status" && dead) return null;
    if (url === "/api/status")
      return { ...obs, machine: { name: SERVICE.machine, addresses: [routed.ip] }, ...(problem ? { health: "warn", problems: [problem] } : {}) };
    if (url.startsWith("/_test/obs")) {
      const asked = new URL(url, "http://x").searchParams;
      problem = asked.get("problem");
      dead = asked.has("dead");
      return { problem, dead };
    }
    if (url.startsWith("/_test/still")) {
      still = new URL(url, "http://x").searchParams.get("on") === "1";
      return { still };
    }
    const head = { schema: 1, read_at: new Date().toISOString(), run_start: "2026-11-20T00:00:00Z", run_id: "e2e:1" };
    // A cambox's read as camera-box 1.8.19 serves it: its outputs, the same
    // flows their receivers report, and an NDI output whose sink is null.
    if (url === "/cam.json") {
      camReads += 1;
      return {
        ...head,
        node: VIDEO.cam,
        kind: "cambox",
        counters_since: "2026-11-20T00:00:01Z",
        capture_frames: camReads * 500,
        // vcapture 1.9.x (vstack#93, dcontroller#292): the pictures never
        // delivered are capture_lost_pictures; capture_lost is the emit
        // grid's repeats, no loss, so it runs far ahead and must never count.
        capture_lost: camReads * 1000,
        capture_lost_pictures: Math.max(0, camReads - 3),
        capture_gap_pictures: Math.max(0, camReads - 3),
        capture_dropped: 0,
        capture_corrupted: 0,
        connections: [
          { id: `ndi:${VIDEO.cam}->usb`, kind: "ndi", direction: "out", source: VIDEO.cam, sink: null, sink_input: null, stream_name: "usb", latency_ms: null, frames_sent: 1000, frames_skipped: 0, frames_duplicated: 0, counters_since: "2026-11-20T00:00:01Z" },
          { id: `jxs:${VIDEO.cam}->10.199.0.9:7002`, kind: "jxs", direction: "out", source: VIDEO.cam, sink: "10.199.0.9:7002", sink_input: null, stream_name: null, latency_ms: 16, bpp: 4, connected: true, frames_sent: 1000, counters_since: "2026-11-20T00:00:01Z" },
        ],
      };
    }
    if (url !== "/obs.json") return null;
    reads += 1;
    if (!still) received += 500;
    return {
      ...head,
      node: VIDEO.obs,
      kind: "obs",
      // Where its PC lost packets (camera-box issue 1553, #283): one loss,
      // given again at every read, and another program's queue alone.
      loss_stages: {
        nic: "rig0", since, read_at: at(0), unread: [],
        lost: { card: 380, kernel: 0, queue: 3942, queue_video: 0 },
        events: [
          { at: lossAt, card: 380, queue: 3892, busy_pct: 85, top: ["python3 25", "chrome 18"] },
          { at: otherAt, queue: 50, busy_pct: 40, top: ["chrome 12"] },
        ],
      },
      connections: [
        {
          id: VIDEO.conn,
          source: VIDEO.cam,
          sink: VIDEO.obs,
          sink_input: "JXS cam-e2e src",
          kind: "jxs",
          direction: "in",
          latency_ms: 40 + (reads % 3),
          frames_received: received,
          frames_duplicated: 0,
          frames_skipped: 0,
          // camera-box's OBS read: lost slices, the pictures they damaged,
          // and what the resend did (camera-box issue 1553, #281).
          slices_lost: Math.max(0, reads - 3) * 20,
          slices_concealed: Math.max(0, reads - 3),
          resend_hold_ms: 70,
          jxs_asked_datagrams: reads * 3,
          jxs_asked_slices: reads * 2,
          jxs_recovered: reads * 2,
          jxs_too_late: reads,
          jxs_requests_sent: reads,
          jxs_dropped_unread: Math.floor(reads / 4),
          relocks: 0,
          decoder_opens: 1,
          counters_since: "2026-11-20T00:00:02Z",
          bpp: 4,
          fps: 25.0,
          bpp_cap: 4,
          quality_at: new Date().toISOString(),
          quality_detail: QUALITY.detail,
          quality_health: "warn",
          quality_problems: [QUALITY.problem],
        },
        // Its program output: the quality camera-box gives the strih's own
        // encoder, as its bundle_state_video.py writes an `out` record (its
        // sink the node itself, no source; no Map line, its node's badge).
        {
          id: VIDEO.pgm,
          sink: VIDEO.obs,
          sink_input: VIDEO.pgmInput,
          kind: "jxs",
          direction: "out",
          counters_since: "2026-11-20T00:00:02Z",
          jxs_frames: reads * 150,
          jxs_dropped_busy: 0,
          bpp: 8,
          fps: 30.0,
          bpp_auto: true,
          encode_ms_avg: 28.2,
          encode_ms_max: 33.4,
          quality_at: new Date().toISOString(),
          quality_detail: QUALITY.pgm,
          quality_health: "ok",
          quality_problems: [],
        },
        // OBS's Dante audio, as camera-box reports it: no video line (#124,
        // owner 5.12); its loss is said on the OBS box.
        {
          id: `dante:${VIDEO.obs}:dante-input`,
          source: null,
          sink: VIDEO.obs,
          sink_input: "dante-input",
          kind: "dante",
          direction: "in",
          latency_ms: null,
          frames_received: reads * 500,
          frames_lost: reads * 7,
          frames_duplicated: 0,
          frames_skipped: 0,
          counters_since: "2026-11-20T00:00:02Z",
        },
      ],
    };
  });
  return Promise.all([list, nodes]);
}

// The rig service's test double (#197): the common contract as small as
// it gets. Its health is its own: "warn" while its NDI source is "CAM 1"
// (not found), "ok" on "CAM 2". A save takes If-Match (412 when stale) and
// refuses the mode 1280x720@50 with a 400 naming the field (a rule its
// schema does not state, so only the service can refuse it).
function startService(at: string): Promise<Server> {
  const first = () => ({ ndi: { source: "CAM 1" }, output: { mode: "1920x1080@50" }, volume_db: -6, mute: false });
  let config: any = first();
  let rev = 1;
  const etag = () => `"rev${rev}"`;
  const schema = {
    title: "Config",
    type: "object",
    properties: {
      ndi: { title: "NDI", type: "object", properties: { source: { title: "Source", type: ["string", "null"], "x-options": "ndi", description: "The NDI source shown" } } },
      output: { title: "Output", type: "object", properties: { mode: { title: "Mode", type: "string", "x-options": "modes" } } },
      volume_db: { title: "Volume", type: "number", minimum: -60, maximum: 12, unit: "dB" },
      mute: { title: "Mute", type: "boolean" },
    },
  };
  // Contract v2 (#260), only while a spec turns it on: the machine it says
  // it runs on, its state, a switch with the box's bearer token.
  let v2 = false;
  let state = "on";
  let busy: string | null = null;
  let slow = 0;
  // Every config PUT refused with 409 and these words (#252: OBS streams),
  // and no answer at all (its PC is off), both until told otherwise.
  let refuse: string | null = null;
  let silent = false;
  // A whole status a spec gives it to say instead of its own (#259: a
  // machine service with its list), until the reset.
  let says: object | null = null;
  const status = () => {
    if (says) return says;
    const found = config.ndi.source === "CAM 2";
    return {
      app: "e2e-display",
      version: "1.2.3",
      run_id: "e2e-run",
      health: found ? "ok" : "warn",
      problems: found ? [] : [`NDI source not found: ${config.ndi.source}`],
      ndi_connected: found,
      fps: found && state === "on" ? 50 : 0,
      ...(v2 ? { contract: 2, machine: { name: SERVICE.machine, addresses: [host] }, state, switchable: true } : {}),
    };
  };
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      const send = (code: number, body: object, tag = false) => {
        res.writeHead(code, { "content-type": "application/json", ...(tag ? { etag: etag() } : {}) });
        res.end(JSON.stringify(body));
      };
      let raw = "";
      req.on("data", (c: Buffer) => (raw += c.toString()));
      req.on("end", () => {
        const at = `${req.method} ${req.url}`;
        if (silent && !req.url?.startsWith("/_test/")) res.destroy();
        // Its own page (#345), and the one the box's config names.
        else if (at === "GET /" || at === "GET /desk") res.writeHead(200, { "content-type": "text/html; charset=utf-8" }).end("<title>stand-in</title>");
        else if (at === "GET /api/status") send(200, status());
        else if (at === "GET /api/config") send(200, config, true);
        else if (at === "GET /api/schema") send(200, schema);
        else if (at === "GET /api/sources")
          send(200, { ndi: [{ name: "CAM 1", address: "a" }, { name: "CAM 2", address: "b" }], modes: ["1920x1080@50", "1280x720@50"], errors: [] });
        else if (at === "PUT /api/config") {
          const asked = JSON.parse(raw);
          if (refuse !== null) send(409, { error: refuse });
          else if (req.headers["if-match"] !== etag()) send(412, { error: "config changed since it was read; read it again" });
          else if (asked.output.mode === "1280x720@50") send(400, { error: "output.mode 1280x720@50 is not offered by this display" });
          else {
            config = asked;
            rev += 1;
            send(200, config, true);
          }
        } else if (at === "PUT /api/state" && v2) {
          // 401 without the token, 409 while told busy, else switched and
          // its status read back (202).
          const asked = JSON.parse(raw).state;
          if (req.headers.authorization !== `Bearer ${SERVICE.token}`) send(401, { error: "no valid token" });
          else if (busy !== null) {
            send(409, { error: busy });
            busy = null;
          } else if (asked !== "on" && asked !== "off") send(400, { error: `state ${asked} is not on or off` });
          else {
            const late = slow;
            slow = 0;
            setTimeout(() => {
              state = asked;
              send(202, status());
            }, late);
          }
        } else if (req.method === "POST" && req.url?.startsWith("/_test/v2")) {
          v2 = new URL(req.url, "http://x").searchParams.get("on") === "1";
          send(200, { v2 });
        } else if (req.method === "POST" && req.url?.startsWith("/_test/busy")) {
          busy = new URL(req.url, "http://x").searchParams.get("error");
          send(200, { busy });
        } else if (req.method === "POST" && req.url?.startsWith("/_test/slow")) {
          slow = Number(new URL(req.url, "http://x").searchParams.get("ms"));
          send(200, { slow });
        } else if (req.method === "POST" && req.url?.startsWith("/_test/refuse")) {
          refuse = new URL(req.url, "http://x").searchParams.get("error");
          send(200, { refuse });
        } else if (req.method === "POST" && req.url?.startsWith("/_test/silent")) {
          silent = new URL(req.url, "http://x").searchParams.get("on") === "1";
          send(200, { silent });
        } else if (at === "POST /_test/status") {
          says = JSON.parse(raw) as object;
          send(200, {});
        } else if (at === "POST /_test/touch") {
          rev += 1;
          send(200, { rev });
        } else if (at === "POST /_test/reset") {
          config = first();
          rev += 1;
          says = null;
          v2 = false;
          state = "on";
          busy = null;
          slow = 0;
          refuse = null;
          silent = false;
          send(200, { rev });
        } else send(404, { error: "not found" });
      });
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// One WebSocket frame a client sent (RFC 6455): its text, `null` for any
// frame that is not one whole masked text frame (FIN set, mask bit set,
// opcode 1: a client must mask, and the command is one frame), `undefined`
// until the whole frame is there.
function textFrame(b: Buffer): string | null | undefined {
  if (b.length < 2) return undefined;
  const fin = (b[0] & 0x80) !== 0;
  if (!fin || (b[1] & 0x80) === 0) return null;
  const op = b[0] & 0x0f;
  let len = b[1] & 0x7f;
  let at = 2;
  if (len === 126) {
    if (b.length < 4) return undefined;
    len = b.readUInt16BE(2);
    at = 4;
  } else if (len === 127) {
    if (b.length < 10) return undefined;
    len = Number(b.readBigUInt64BE(2));
    at = 10;
  }
  const masked = (b[1] & 0x80) !== 0;
  if (b.length < at + (masked ? 4 : 0) + len) return undefined;
  const mask = masked ? b.subarray(at, at + 4) : null;
  if (masked) at += 4;
  const data = Buffer.from(b.subarray(at, at + len));
  if (mask) for (let i = 0; i < data.length; i++) data[i] ^= mask[i % 4];
  return op === 1 ? data.toString("utf8") : null;
}

// A rig service that serves no settings (#202) and takes tally numbers
// (#246), as strih-tally on SNV (11.12.2026): its status is JSON with its
// lettered lights in `links` (B on WiFi, C driven by a cambox, an old light
// with no letter), the number wanted per letter (A has no light connected)
// and `set_number`; every other path answers HTTP 426 and a text body (its
// lamps' WebSocket server). A WebSocket on the same port takes the text
// `SET-ID-OF <A-Z> <1-99>`: `wanted` at once, and the WiFi light with that
// letter joins again a second later on `cam<n>` (its id ends with its
// number, as strih-tally's). There is no `ws` package and node 20 has no
// WebSocket server: the upgrade and the one masked frame are read here
// (an upgrade only on `/`, with its own address as Host and
// `Sec-WebSocket-Version: 13`; anything else is refused). Its status names
// each letter's last driver in `drivers` (camera-box issue 1587: kept while
// a light is off) until `POST /_test/drivers?on=0` takes it away (a
// strih-tally before it: the server's own memory then stands in).
// `GET /_test/heard` lists every message with its User-Agent; `POST
// /_test/off?letter=C` switches a light off (its link goes, its wanted and
// its driver stay); `POST /_test/driver?letter=B&by=cambox` changes who
// drives it; `POST /_test/reset` puts the lights back and forgets them.
function startNoSettings(at: string): Promise<Server> {
  const [host, port] = at.split(":");
  const first = () => ({
    lights: [
      { id: "ESP-E2E0B1-5", to: "cam5", kind: "tally", direction: "down", health: "ok", problems: [] as string[], detail: "off", ip: "10.199.0.50", letter: "B", board: "esp32s3", fw: 10, driven_by: "wifi" },
      { id: "ESP-E2E0C1-2", to: "cam2", kind: "tally", direction: "down", health: "ok", problems: [] as string[], detail: "program · Cam 2", ip: "10.199.0.51", letter: "C", board: "esp8266", fw: 9, driven_by: "cambox" },
      { id: "ESP-E2E0D1-8", to: "cam8", kind: "tally", direction: "down", health: "ok", problems: [] as string[], detail: "off", ip: "10.199.0.52", letter: null, board: null, fw: 7, driven_by: null },
    ] as { id: string; to: string; letter: string | null; driven_by: string | null; [k: string]: unknown }[],
    wanted: { A: 7, B: 5, C: 2 } as Record<string, number>,
    drivers: { B: "wifi", C: "cambox" } as Record<string, string> | null,
  });
  let state = first();
  let heard: { text: string; agent: string }[] = [];
  const status = () => ({
    app: NOSETTINGS.app,
    version: "sha256:e2e",
    run_id: "e2e-run",
    health: "ok",
    problems: [],
    pgm: 2,
    pvw: 5,
    links: state.lights,
    wanted: state.wanted,
    ...(state.drivers ? { drivers: state.drivers } : {}),
    set_number: `send the text \`SET-ID-OF <A-Z> <1-99>\` over this service's WebSocket (port ${port}); the light with that letter takes the number when it is on WiFi`,
  });
  const take = (text: string) => {
    const m = /^SET-ID-OF ([A-Z]) (\d{1,2})$/.exec(text.trim());
    if (!m) return;
    const [, letter, n] = m;
    if (Number(n) < 1) return;
    state.wanted[letter] = Number(n);
    const light = state.lights.find((l) => l.letter === letter && l.driven_by === "wifi");
    if (!light) return;
    setTimeout(() => {
      light.to = `cam${n}`;
      light.id = light.id.replace(/-\d+$/, `-${n}`);
    }, 1000);
  };
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      req.resume();
      req.on("end", () => {
        const json = (body: unknown) => {
          res.writeHead(200, { "content-type": "application/json" });
          res.end(JSON.stringify(body));
        };
        const url = new URL(req.url ?? "/", "http://fake");
        const asked = `${req.method} ${url.pathname}`;
        const light = () => state.lights.find((l) => l.letter === url.searchParams.get("letter"));
        if (asked === "GET /api/status") json(status());
        else if (asked === "GET /_test/heard") json(heard);
        else if (asked === "POST /_test/reset") {
          state = first();
          heard = [];
          json({ reset: true });
        } else if (asked === "POST /_test/off" && light()) {
          // The light is switched off: its link goes, its wanted stays.
          const off = light();
          state.lights = state.lights.filter((l) => l !== off);
          json({ off: off?.letter });
        } else if (asked === "POST /_test/driver" && light()) {
          // The light is plugged into a cambox (or back on WiFi): its link
          // and the service's last-seen driver both say so.
          const l = light()!;
          l.driven_by = url.searchParams.get("by");
          if (state.drivers && l.letter && l.driven_by) state.drivers[l.letter] = l.driven_by;
          json({ driven_by: l.driven_by });
        } else if (asked === "POST /_test/lamp" && url.searchParams.get("id") && url.searchParams.get("to")) {
          // A lamp link of tally v0.1.2's shape (#265): a light (with a
          // letter) or a cambox's USB bridge (`<cam>-usb`, no letter), who
          // drives it and its own WiFi signal; a second ask for an id
          // replaces it.
          const p = url.searchParams;
          const rssi = p.get("rssi");
          const lamp = {
            id: p.get("id")!, to: p.get("to")!, kind: "tally", direction: "down", health: "ok", problems: [] as string[],
            detail: "off", ip: "10.199.0.53", letter: p.get("letter"), board: p.get("letter") ? "esp32s3" : null,
            fw: p.get("letter") ? 12 : null, driven_by: p.get("by"), rssi_dbm: rssi === null ? null : Number(rssi), temp_c: null,
          };
          state.lights = [...state.lights.filter((l) => l.id !== lamp.id), lamp];
          json(lamp);
        } else if (asked === "POST /_test/drivers") {
          state.drivers = url.searchParams.get("on") === "0" ? null : (state.drivers ?? first().drivers);
          json({ drivers: state.drivers });
        } else {
          res.writeHead(426, { "content-type": "text/plain" });
          res.end("Failed to open a WebSocket connection: missing Connection header.\n\nYou cannot access a WebSocket server directly with a browser. You need a WebSocket client.\n");
        }
      });
    });
    server.on("upgrade", (req, socket, head: Buffer) => {
      const key = req.headers["sec-websocket-key"];
      // strih-tally's lamps' server: its own path, its own address, the
      // protocol's only version; anything else is refused.
      const ours =
        typeof key === "string" &&
        (req.headers.upgrade ?? "").toLowerCase() === "websocket" &&
        req.url === "/" &&
        req.headers.host === NOSETTINGS.at &&
        req.headers["sec-websocket-version"] === "13";
      if (!ours) {
        socket.on("error", () => socket.destroy());
        socket.end("HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
        return;
      }
      const accept = createHash("sha1").update(`${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
      socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
      const agent = req.headers["user-agent"] ?? "";
      let got = Buffer.from(head);
      const read = () => {
        const text = textFrame(got);
        if (text === undefined) return false;
        if (text === null) {
          // Not one whole masked text frame: refused, nothing taken.
          socket.destroy();
          return true;
        }
        heard.push({ text, agent });
        take(text);
        // A close frame, then the end: one message per connection.
        socket.end(Buffer.from([0x88, 0x00]));
        return true;
      };
      socket.on("error", () => socket.destroy());
      if (read()) return;
      const more = (d: Buffer) => {
        got = Buffer.concat([got, d]);
        if (read()) socket.off("data", more);
      };
      socket.on("data", more);
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// vdisplay's test double (#197; config v2 since vstack v0.1.42, #227;
// `cpus` since v0.1.43, #241; the Dante channel retired in v0.1.46, #267):
// vdisplay v0.1.46's own schema and sources, a config of two screens
// (HDMI-A-3 has none yet: a port never set) and no CPU cores set, a status
// in its own shape (`screens` per connector, `receivers`, `cpus` in force
// and `cpus_error`), an ETag per revision and a PUT that takes If-Match
// (412 when stale). As v0.1.46 does, a PUT's `audio.dante_channel` is
// taken only as null and never written back, and a `dante` sound source is
// refused (400). It keeps each request's User-Agent for `GET
// /_test/agents` and each PUT's body as sent for `GET /_test/puts`.
function startVdisplay(at: string): Promise<Server> {
  // The schema as its file is, never through JSON.stringify: its float
  // defaults (`0.0`, `-1.0`) reach the page as vdisplay writes them.
  const schema = readFileSync(resolve(__dirname, "fixtures/vdisplay-schema.json"), "utf8");
  const sources = JSON.parse(readFileSync(resolve(__dirname, "fixtures/vdisplay-sources.json"), "utf8"));
  // A screen as vdisplay's own `GET /api/config` writes it (its order).
  const screen = (enabled: boolean, ndi: string | null) => ({
    enabled,
    video: { ndi_source: ndi, bandwidth: "full" },
    audio: { source: "ndi", sync: "lowest_latency", pcm: "default", latency_ms: 60, gain_db: 0.0, limiter_ceiling_dbfs: -1.0 },
    output: { card: "auto", mode: "auto" },
  });
  const first = () => ({
    version: 2,
    cpus: null,
    screens: { "HDMI-A-1": screen(true, null), "HDMI-A-2": screen(false, "CAM-A (Arena - TXT)") },
  });
  // The cores its unit allows (a four-core box): `null` runs on all of
  // them; a set inside them is in force; one with a core outside is not
  // applied, the set in force stays and `cpus_error` says why (its health
  // warns), as vdisplay v0.1.43 does.
  const allowed = [0, 1, 2, 3];
  const cores = (cfg: any): { cpus: number[]; cpus_error: string | null } => {
    if (cfg.cpus == null) return { cpus: allowed, cpus_error: null };
    const out = (cfg.cpus as number[]).filter((c) => !allowed.includes(c));
    if (out.length === 0) return { cpus: cfg.cpus, cpus_error: null };
    return { cpus: allowed, cpus_error: `core ${out.join(", ")} is not one the unit allows (0-3): kept 0-3` };
  };
  // A screen's status in v0.1.42's shape (a live one's figures: counters,
  // rates with long floats, a window); a disabled screen is dark and ok.
  const rates = (on: boolean) => ({
    video_received_fps: on ? 28.994724033030778 : 0.0,
    video_presented_fps: on ? 28.994724033030778 : 0.0,
    video_dropped_ps: 0.0,
    audio_frames_ps: on ? 57.98944806606156 : 0.0,
    audio_underruns_ps: on ? 6.998726490731567 : 0.0,
    minor_faults_ps: 0.0,
    cpu_pct: on ? 4.051903449555161 : 0.0,
    draw_median_us: on ? 1305 : null,
    draw_p99_us: on ? 2210 : null,
  });
  const screenStatus = (key: string, s: any) => {
    const on = !!s.enabled;
    return {
      health: "ok",
      problems: [],
      enabled: on,
      output: on ? `/dev/dri/card0 ${key} 1920x1080@50` : null,
      ndi_connected: on,
      ndi_source_name: on ? (s.video.ndi_source ?? "CAM-A (Arena - BG)") : null,
      ndi_color: on ? "UYVY_BGRA" : null,
      ndi_bandwidth: on ? s.video.bandwidth : null,
      output_format: on ? "UYVY" : null,
      totals: on
        ? { video_received: 37955, video_presented: 37949, video_dropped: 6, video_unreadable: 0, audio_frames: 75902, audio_underruns: 7165, audio_overruns: 0, audio_reopen_drops: 0, av_corrections: 12, minor_faults: 861, cpu_us: 31912 }
        : { video_received: 0, video_presented: 0, video_dropped: 0, video_unreadable: 0, audio_frames: 0, audio_underruns: 0, audio_overruns: 0, audio_reopen_drops: 0, av_corrections: 0, minor_faults: 0, cpu_us: 0 },
      rates: rates(on),
      av_offset_ms: on ? 99.189 : 0.0,
      sound_delay_ms: on ? 112.4 : null,
      picture_delay_ms: on ? 13.2 : null,
      picture_hold_ms: on ? 99.2 : 0.0,
      limiter_reduction_db: 0.0,
      window: on ? { secs: 5.0000293939999665, rates: { ...rates(on), video_received_fps: 29.79982481279009 }, av_offset_ms: 106.748 } : null,
    };
  };
  // One receiver per distinct (source, stream) of the enabled screens.
  const receivers = (cfg: any) => {
    const out: any[] = [];
    for (const [key, s] of Object.entries<any>(cfg.screens ?? {})) {
      if (!s.enabled) continue;
      const r = out.find((x) => x.source === s.video.ndi_source && x.bandwidth === s.video.bandwidth);
      if (r) r.screens.push(key);
      else out.push({ source: s.video.ndi_source, bandwidth: s.video.bandwidth, connected: s.video.ndi_source ?? "CAM-A (Arena - BG)", screens: [key] });
    }
    return out;
  };
  let config: any = first();
  let rev = 1;
  let agents: string[] = [];
  let puts: string[] = [];
  const etag = () => `"vd${rev}"`;
  // v0.1.46's refusal of a config naming Dante (vstack#76), as it words it;
  // null otherwise, the retired key taken off (never written back).
  const retired = (body: any): string | null => {
    for (const s of Object.values<any>(body.screens ?? {})) {
      const audio = s?.audio ?? {};
      if (audio.source === "dante") return "config: unknown variant `dante`, expected `ndi` or `off`";
      if ("dante_channel" in audio && audio.dante_channel !== null)
        return "config: dante_channel: retired, only null is read (vstack#76: no Dante inside vdisplay, the sound on media boxes is dstack's dlisten)";
      delete audio.dante_channel;
    }
    return null;
  };
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      const send = (code: number, body: object, tag = false) => {
        res.writeHead(code, { "content-type": "application/json", ...(tag ? { etag: etag() } : {}) });
        res.end(JSON.stringify(body));
      };
      let raw = "";
      req.on("data", (c: Buffer) => (raw += c.toString()));
      req.on("end", () => {
        const at = `${req.method} ${req.url}`;
        if (!req.url?.startsWith("/_test/")) agents.push(`${at} ${req.headers["user-agent"] ?? ""}`);
        if (at === "GET /api/status") {
          const { cpus, cpus_error } = cores(config);
          send(200, {
            app: "vdisplay",
            version: "0.1.46",
            run_id: "e2e-vdisplay",
            health: cpus_error ? "warn" : "ok",
            problems: cpus_error ? [`cpus: ${cpus_error}`] : [],
            config,
            config_error: null,
            console_error: null,
            cpu_pct: 4.051903449555161,
            minor_faults_ps: 0.0,
            cpus,
            cpus_error,
            listing_busy_s: null,
            screens: Object.fromEntries(Object.entries<any>(config.screens ?? {}).map(([k, s]) => [k, screenStatus(k, s)])),
            receivers: receivers(config),
          });
        } else if (at === "GET /api/config") send(200, config, true);
        else if (at === "GET /api/schema") {
          res.writeHead(200, { "content-type": "application/json" });
          res.end(schema);
        } else if (at === "GET /api/sources") send(200, sources);
        else if (at === "PUT /api/config") {
          puts.push(raw);
          const body = JSON.parse(raw);
          // vdisplay parses and checks the body before If-Match: a body
          // naming Dante, or one that lost the config format the form
          // never shows (`version`, const 2), is refused (400) even when
          // stale.
          const refused = retired(body);
          if (refused) send(400, { error: refused });
          else if (body.version !== 2) send(400, { error: "version: must be 2" });
          else if (req.headers["if-match"] !== etag()) send(412, { error: "config changed since it was read; read it again" });
          else {
            config = body;
            rev += 1;
            send(200, config, true);
          }
        } else if (at === "GET /_test/agents") send(200, agents);
        else if (at === "GET /_test/puts") send(200, puts);
        else if (at === "POST /_test/reset") {
          config = first();
          agents = [];
          puts = [];
          rev += 1;
          send(200, { rev });
        } else send(404, { error: "not found" });
      });
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// The intercom hub's test double (#198): its legs in `links`. Each leg's
// health is the hub's own word; `POST /_test/link?id=<leg>&health=<word>`
// sets one (a "bad" leg carries a problem), `&state=off` says it is not in
// use (#345). Two legs name their latency
// (`latency_ms`, airuleset#1453), two do not. Its settings are the real
// hub's (#213, intercom-hub 1.9.51's own `/api/schema` and a config of
// that shape, `e2e/fixtures/intercom-*.json`): a group of items with the
// same fields, an ETag per revision, a PUT that takes If-Match. `POST
// /_test/reset` puts every leg back to "ok" and the first config back. Its
// `event_live` is the suite's production (#259, `[alarms]` in the config):
// false until `POST /_test/live?on=1`.
function startIntercom(at: string): Promise<Server> {
  const legs = () => [
    { id: "desk", to: SERVICE.device, kind: "dante", direction: "both", health: "ok", problems: [] as string[], detail: "48 kHz · RX 4 / TX 0" },
    { id: "screen", to: "e2e-display", kind: "hdmi", direction: "down", health: "ok", problems: [] as string[], detail: "1920x1080@50" },
    { id: "cam", to: VIDEO.cam, kind: "vban", direction: "both", health: "ok", problems: [] as string[], detail: "48 kHz · 12 ms · loss 0%", latency_ms: 12 },
    { id: "phone", to: INTERCOM.phone, kind: "webrtc", direction: "up", health: "ok", problems: [] as string[], detail: "opus 32 kbit/s · 40 ms", latency_ms: 40.5 },
  ];
  const schema = JSON.parse(readFileSync(resolve(__dirname, "fixtures/intercom-schema.json"), "utf8"));
  const first = () => JSON.parse(readFileSync(resolve(__dirname, "fixtures/intercom-config.json"), "utf8"));
  let config: any = first();
  let rev = 1;
  const etag = () => `"ic${rev}"`;
  let links = legs();
  let live = false;
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      const send = (code: number, body: object, tag = false) => {
        res.writeHead(code, { "content-type": "application/json", ...(tag ? { etag: etag() } : {}) });
        res.end(JSON.stringify(body));
      };
      let raw = "";
      req.on("data", (c: Buffer) => (raw += c.toString()));
      req.on("end", () => {
        const url = new URL(req.url ?? "/", "http://x");
        const at = `${req.method} ${url.pathname}`;
        if (at === "GET /api/status")
          send(200, { app: "intercom", version: "0.4.0", run_id: "e2e-hub", health: "ok", problems: [], links, clients: 2, event_live: live });
        else if (at === "GET /api/config") send(200, config, true);
        else if (at === "GET /api/schema") send(200, schema);
        else if (at === "GET /api/sources") send(200, { errors: [] });
        else if (at === "PUT /api/config") {
          if (req.headers["if-match"] !== etag()) send(412, { error: "config changed since it was read; read it again" });
          else {
            config = JSON.parse(raw);
            rev += 1;
            send(200, config, true);
          }
        } else if (at === "POST /_test/link") {
          const leg = links.find((l) => l.id === url.searchParams.get("id"));
          const health = url.searchParams.get("health") ?? "";
          if (!leg) send(404, { error: "no such leg" });
          else {
            leg.health = health;
            leg.problems = health === "bad" ? ["no packets for 4 s"] : [];
            const state = url.searchParams.get("state");
            links = links.map((l) => (l === leg && state ? { ...l, state } : l));
            send(200, { ok: true });
          }
        } else if (at === "POST /_test/live") {
          live = url.searchParams.get("on") === "1";
          send(200, { live });
        } else if (at === "POST /_test/reset") {
          links = legs();
          live = false;
          config = first();
          rev += 1;
          send(200, { ok: true });
        } else send(404, { error: "not found" });
      });
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

function startDsync(at: string, schema: number | null): Promise<Server> {
  const status = {
    ...(schema === null ? {} : { schema }),
    version: "0.9.4",
    mode: "LOCK",
    ptp_phase_error_us: 3.25,
    ptp_phase_locked: true,
    last_ptp_rx_age_s: 0.4,
    ptp_rx_pps: 8,
    gm_uuid: [0, 29, 193, 170, 187, 204],
    gm_source_ip: "10.199.0.200",
    drift_ppm: -1.75,
    fallback_role: "none",
    clock_alarm: { active: false, since: null, reason: "" },
    offset_ns: 123456789012,
    settled: true,
  };
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      const lock = /^\/lock\?locked=([01])$/.exec(req.url ?? "");
      const run = /^\/run\?node=([\d.:]+)&on=([01])$/.exec(req.url ?? "");
      if (run) {
        // Another stand-in's dsync stops or starts again: its port refuses
        // meanwhile, as on a PC that runs without dsync (#259).
        const other = dsyncs.get(run[1])!;
        const done = () => res.writeHead(200, { "content-type": "application/json" }).end("{}");
        if (run[2] === "1" && !other.listening) {
          const [h, p] = run[1].split(":");
          other.listen(Number(p), h, done);
        } else if (run[2] === "0" && other.listening) {
          other.close(done);
          other.closeAllConnections();
        } else {
          done();
        }
      } else if (lock) {
        status.ptp_phase_locked = lock[1] === "1";
        status.mode = lock[1] === "1" ? "LOCK" : "ACQ";
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ ok: true }));
      } else if (req.url === "/status") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify(status));
      } else {
        res.writeHead(404).end();
      }
    });
    dsyncs.set(at, server);
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

const dsyncs = new Map<string, Server>();

// A PC whose dsync hangs: it takes the ask and never answers.
function startSilent(at: string): Promise<Server> {
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer(() => {});
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// A real Dante device (dstack's dstack-dev) on the routed address, so
// the server discovers and reads it like any device on the Dante network.
export default async function globalSetup(config: FullConfig) {
  const bin = resolve(root, "target/debug/dstack-dev");
  const device = resolve(run, "device.toml");
  const state = resolve(run, "state.toml");
  copyFileSync(resolve(__dirname, "fixtures/state.toml"), state);
  writeFileSync(
    device,
    readFileSync(resolve(__dirname, "fixtures/device.toml"), "utf8") + `state_file = "${state}"\n`,
  );
  // The device's local status endpoint (dtray's, on 127.0.0.1) takes a
  // free port and logs it: a spec asks it as a local client (#97).
  const portFile = resolve(run, "status_port");
  rmSync(portFile, { force: true });
  const child: ChildProcess = spawn(
    bin,
    ["--config", device, "--ip", routed.ip, "--clock", "system", "--control", resolve(run, "control.sock")],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  for (const [from, to] of [
    [child.stdout, process.stdout],
    [child.stderr, process.stderr],
  ] as const) {
    from?.on("data", (chunk: Buffer) => {
      to.write(chunk);
      const port = /local status endpoint on 127\.0\.0\.1.*port=(\d+)/.exec(chunk.toString())?.[1];
      if (port) writeFileSync(portFile, port);
    });
  }
  const failed = new Promise<never>((_, reject) => {
    child.once("error", reject);
    child.once("exit", (code) => reject(new Error(`dstack-dev exited with ${code}`)));
  });
  // Up once it answers on its control socket.
  const deadline = Date.now() + 20_000;
  for (;;) {
    const ok = await Promise.race([
      new Promise<boolean>((res) => {
        const c = spawn(bin, ["ctl", "--socket", resolve(run, "control.sock"), "status"], { stdio: "ignore" });
        c.once("exit", (code) => res(code === 0));
      }),
      failed,
    ]);
    if (ok) break;
    if (Date.now() > deadline) {
      child.kill("SIGTERM");
      throw new Error("dstack-dev did not come up in 20 s");
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  child.removeAllListeners("exit");
  const bridge = await startBridge();
  const dsync = [
    await startDsync(DSYNC.up, 1),
    await startDsync(DSYNC.old, null),
    await startDsync(DSYNC.newer, 2),
    await startSilent(DSYNC.down),
  ];
  const dns = await startDns();
  const pin = await startPin();
  const video = await startVideo();
  const service = await startService(SERVICE.at);
  const intercom = await startIntercom(INTERCOM.at);
  const vdisplay = await startVdisplay(VDISPLAY.at);
  const nosettings = await startNoSettings(NOSETTINGS.at);
  const rig = await startRig();
  const switches = await startSwitches();
  await linkRead(config.projects[0].use.baseURL!);
  return async () => {
    await switches();
    dns.close();
    for (const s of [...dsync, pin, ...video, service, intercom, vdisplay, nosettings, rig]) await new Promise((done) => s.close(done));
    for (const [c, what] of [
      [child, "dstack-dev"],
      [bridge, "bridge_device"],
    ] as const) {
      const exited = new Promise<number | null>((res) => c.once("exit", res));
      c.kill("SIGTERM");
      const code = await exited;
      if (code !== 0) throw new Error(`${what} stopped with ${code}`);
    }
  };
}

// The event set names the test device's wired link (`EVENT.deviceLink`), red
// on its box until the server read the switches' MAC tables after its start:
// every spec starts with that read done.
async function linkRead(base: string): Promise<void> {
  const from = Date.now();
  for (;;) {
    const items = ((await (await fetch(`${base}/api/readiness`)).json()).items ?? []) as { name: string; state: string; why: string }[];
    const link = items.find((i) => i.name === EVENT.deviceLink);
    if (link?.state === "ok") break;
    if (Date.now() - from > 90_000) throw new Error(`the test device's link is not read in 90 s: ${link?.why ?? "not in the event set"}`);
    await new Promise((r) => setTimeout(r, 500));
  }
  console.log(`the test device's link is read after ${Date.now() - from} ms`);
}

// The bridge test device (#108): a real dstack device holding bridge
// figures (crates/server/examples/bridge_device.rs), on the namespace's
// second address (isolated.sh), up once it says it serves.
async function startBridge(): Promise<ChildProcess> {
  const bin = resolve(root, "target/debug/examples/bridge_device");
  const config = resolve(run, "bridge-device.toml");
  writeFileSync(
    config,
    readFileSync(resolve(__dirname, "fixtures/bridge-device.toml"), "utf8") +
      `state_file = "${resolve(run, "bridge-state.toml")}"\n`,
  );
  rmSync(resolve(run, "bridge-state.toml"), { force: true });
  const child = spawn(bin, [config, BRIDGE_IP, resolve(run, "bridge-control.sock")], {
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stderr?.on("data", (c: Buffer) => process.stderr.write(c));
  await new Promise<void>((ok, fail) => {
    const timer = setTimeout(() => fail(new Error("bridge_device did not come up in 20 s")), 20_000);
    child.stdout?.on("data", (c: Buffer) => {
      process.stdout.write(c);
      if (c.toString().includes("bridge_device: serving")) {
        clearTimeout(timer);
        ok();
      }
    });
    child.once("error", fail);
    child.once("exit", (code) => fail(new Error(`bridge_device exited with ${code}`)));
  });
  child.removeAllListeners("exit");
  return child;
}

export const BRIDGE_IP = "10.199.0.2";
