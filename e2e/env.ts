import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

export const root = resolve(__dirname, "..");
// Not under test-results: Playwright empties that directory when it starts.
export const run = resolve(__dirname, ".run");
mkdirSync(run, { recursive: true });

// The interface and IPv4 of the default route: where the test device runs
// and where the server discovers it.
function routedIface(): { iface: string; ip: string } {
  const out = execFileSync("ip", ["-4", "route", "get", "192.0.2.1"], { encoding: "utf8" });
  const iface = /\bdev (\S+)/.exec(out)?.[1];
  const ip = /\bsrc (\S+)/.exec(out)?.[1];
  if (!iface || !ip) throw new Error(`no default route: ${out}`);
  return { iface, ip };
}

export const routed = routedIface();

// A dsync clock service is another program on another PC (dcontroller #124):
// the suite stands a small HTTP server in for it, answering `/status` with
// the fields dsync's contract names. The second takes the ask and never
// answers: a node that is silent (one that refuses is an alarm of its own on
// every page, #259). Two more stand in for an older dsync
// that names no status schema and a newer one on schema 2 (#124).
export const DSYNC = {
  up: "127.0.0.1:18898",
  down: "127.0.0.1:18899",
  old: "127.0.0.1:18897",
  newer: "127.0.0.1:18896",
} as const;

// camera-box's video nodes (#124 phase 1, contract camera-box#1540): the
// suite stands in for the node list and two nodes; the OBS node reports one
// JPEG XS input from the cambox whose frames start to be lost after a few
// reads, so its line turns red. Its JPEG XS records carry their quality
// (#245, camera-box issue 1589, the shapes of its bundle_state_video.py):
// the input is `warn` with one problem (`QUALITY`), its program output
// (`pgm`: an `out`, its sink the OBS node itself, no source, no Map line;
// its quality is the OBS box's badge) is `ok`.
// The names the stand-in DNS gives (#345), and the page the box's config
// names for the far sender's bridge. The rig service at that address (`SERVICE`)
// answers with a page of its own.
export const NAMES = {
  host: "e2e-desk.lan",
  other: "a.lan",
  page: { name: "Desk", url: `http://e2e-desk.lan:18790/desk`, local: ["http://e2e-desk.lan/", "http://10.0.7.30/"] },
} as const;

// The rig's pin file (#277): camera-box's `*-release.pin` shape, naming
// the dstack every stand-in device runs (the server's own pinned tag), so
// the test device (its `model`) is on its pin.
export const PIN = {
  at: "127.0.0.1:18892",
  path: "/e2e-release.pin",
  key: "E2E_RELEASE_DSTACK_VERSION",
  model: "test-box",
  version: /^dstack = .*tag = "v([0-9.]+)"/m.exec(readFileSync(resolve(root, "crates/server/Cargo.toml"), "utf8"))![1],
} as const;

export const VIDEO = {
  list: "127.0.0.1:18895",
  nodes: "127.0.0.1:18894",
  cam: "cam-e2e",
  obs: "obs-e2e",
  conn: "jxs:cam-e2e->obs-e2e:JXS cam-e2e src",
  pgm: "jxs:obs-e2e:camera-box JPEG XS program",
  pgmInput: "camera-box JPEG XS program",
} as const;
export const QUALITY = {
  detail: "4 bpp (cap 4) · 25.0 fps · lost 0/5 s",
  problem: "25.0 fps, below 27",
  pgm: "8 bpp (auto) · 30.0 fps · encode 28.2/33.4 ms · dropped 0/5 s",
} as const;
// The E2E browser is automated (`navigator.webdriver`), so the page marks
// its record of use and the server keeps none of it (#223, songplayer's
// rule). A spec that checks a use is recorded opens its page as a person's
// browser: `navigator.webdriver` false from the page's first script.
export async function asPerson(page: import("@playwright/test").Page) {
  await page.addInitScript(() => {
    Object.defineProperty(Navigator.prototype, "webdriver", { get: () => false, configurable: true });
  });
}

/** A click on a box of the Map, at its title: a page's link, which has a
 * click of its own, may stand lower in it. The drawing is replaced on a read
 * and moves when a panel closes or a line of the page changes its height, so
 * the click waits until the box stands still and is the topmost thing there;
 * a click a few px beside it would choose the line that ends at it. */
export async function clickBox(box: import("@playwright/test").Locator): Promise<void> {
  const { expect } = await import("@playwright/test");
  const page = box.page();
  const title = () =>
    box
      .locator("rect")
      .first()
      .evaluate((rect) => {
        const b = rect.getBoundingClientRect();
        const [x, y] = [b.x + b.width / 2, b.y + 14];
        return { x, y, top: rect.closest("g.node")!.contains(document.elementFromPoint(x, y)) };
      }, undefined, { timeout: 2_000 });
  await expect(async () => {
    await scrollTo(box);
    const at = await title();
    await page.waitForTimeout(100);
    expect(await title()).toEqual({ ...at, top: true });
    await page.mouse.click(at.x, at.y);
  }).toPass({ timeout: 20_000 });
}

// Scrolls an element of the Map into view. The Map's drawing is replaced
// whenever its data or what the mouse points at changes (#206), so the
// element a scroll resolved can be detached before the scroll ends ("Element
// is not attached to the DOM", main CI run 48514672276): the scroll is tried
// again, up to 10 times.
// Points the mouse at a Map line: at a point of it where nothing else lies
// over it, the middle first. A line says its latency only so (#345).
export async function pointAt(page: import("@playwright/test").Page, line: import("@playwright/test").Locator): Promise<{ x: number; y: number }> {
  await scrollTo(line);
  for (let i = 0; i < 50; i++) {
    const at = await line
      .locator("path.hit")
      .evaluate((p) => {
        const path = p as SVGPathElement;
        const edge = path.closest("[data-edge]")!;
        const len = path.getTotalLength();
        const m = path.getScreenCTM()!;
        for (const t of [0.5, 0.42, 0.58, 0.34, 0.66, 0.26, 0.74, 0.18, 0.82]) {
          const pt = path.getPointAtLength(len * t);
          const x = pt.x * m.a + pt.y * m.c + m.e;
          const y = pt.x * m.b + pt.y * m.d + m.f;
          const top = document.elementFromPoint(x, y)?.closest("[data-edge]");
          if (top?.getAttribute("data-edge") === edge.getAttribute("data-edge")) return { x, y };
        }
        return null;
      })
      .catch(() => null);
    if (at) {
      await page.mouse.move(at.x, at.y);
      return at;
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error("no free point on the line");
}

export async function scrollTo(l: import("@playwright/test").Locator) {
  for (let i = 0; ; i++) {
    try {
      await l.scrollIntoViewIfNeeded({ timeout: 2_000 });
      return;
    } catch (e) {
      if (i >= 9) throw e;
    }
  }
}

// The entries a later read of `/api/changes` has that an earlier read had
// not, newest first. The list keeps only the newest 200 changes people made
// and the newest 200 status entries (#123): once a run fills it, the oldest
// fall off as new ones come, so a difference of lengths undercounts. New
// entries are always at the top and never the ones trimmed.
export function newEntries<T>(before: T[], now: T[]): T[] {
  const left = new Map<string, number>();
  for (const e of before) {
    const k = JSON.stringify(e);
    left.set(k, (left.get(k) ?? 0) + 1);
  }
  return now.filter((e) => {
    const k = JSON.stringify(e);
    const n = left.get(k) ?? 0;
    if (n > 0) left.set(k, n - 1);
    return n === 0;
  });
}

// What the Map's strip says is wrong with one box, one line or one entry of
// the event set (#345, #454): `name` as the strip names it, a PC's service
// with its PC's name before it, a line as "from → to". The strip lists six
// red ones and holds back the rest and all amber ones: a spec that needs one
// of those opens it first (`allProblems`).
export const problem = (page: import("@playwright/test").Page, name: string) =>
  page.getByTestId("map-tiles-top").getByTestId(/^(map-problem|event-trouble)$/).filter({ has: page.locator(".tile-title").getByText(name, { exact: true }) });

/// Keeps the strip's whole list open, by its own button, from the next page
/// load on: the suite's clock is red (its second dsync node has nothing
/// behind it), so the amber ones wait behind the button.
export const allProblems = (page: import("@playwright/test").Page) =>
  page.addInitScript(() => {
    setInterval(() => {
      const more = document.querySelector<HTMLElement>('[data-testid="map-problems-more"]');
      if (more && more.innerText !== "fewer") more.click();
    }, 250);
  });

/// The suite's test device sends to itself on the runner's own CPU: on a busy
/// one it starves and really loses packets (#395), so its box is red for a
/// reason of its own. A spec that checks another trouble's colour on it reads
/// the server's real `/api/losses` without what was lost in the last minutes.
export const noLosses = (page: import("@playwright/test").Page) =>
  page.route("**/api/losses", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    for (const n of json.nodes) delete n.recent;
    await route.fulfill({ response, json });
  });

/// Opens the menu behind the burger and goes to a page (#122: the menu is
/// closed until asked for). A page in the closed "Advanced" group (#221:
/// map-tables, clock, network, changes) is behind its head: opened first.
export async function nav(page: import("@playwright/test").Page, slug: string) {
  await page.getByTestId("menu-button").click();
  const tab = page.getByTestId(`tab-${slug}`);
  const group = page.getByTestId("menu-advanced");
  if ((await tab.locator("xpath=ancestor::details[@data-testid='menu-advanced']").count()) > 0 && !(await group.evaluate((d) => (d as HTMLDetailsElement).open))) {
    await page.getByTestId("menu-advanced-open").click();
  }
  await tab.click();
}

// A far sender's bridge (#190): the server hosts one for `sender`, a Dante
// device `<sender>-bridge` on the routed address (Dante's default ports are
// the test device's), its stream on e2e1 (`isolated.sh`), where the stand-in
// sender (`target/debug/examples/far_send`) sends from `senderIp`. The
// server starts and stops it with `e2e/far-ctl.sh` (systemd's stand-in).
export const FAR = {
  sender: "e2e-nb",
  device: "e2e-nb-bridge",
  senderIp: "10.198.0.1",
  stream: "10.198.0.5:4790",
} as const;

// A rig service under the common contract (#197, airuleset
// rules/av-rig-services.md): an external network service, so the suite
// stands a test double in for it (`global-setup.ts`). It listens on the
// test device's address, so its box stands under that device's on the Map.
// `/_test/touch` stands in for another client's save (the ETag moves),
// `/_test/reset` puts its first config back. Contract v2 (#260) only while
// `POST /_test/v2?on=1`: its status then says its machine (`machine`, the
// test device's address among its addresses) and its state, and `PUT
// /api/state` switches it with the bearer token in `tokenFile` (the box
// config's `token_file`; a low-entropy test value, never a real one);
// `POST /_test/busy?error=<words>` makes the next switch a 409 with them,
// `POST /_test/slow?ms=<n>` one that takes so long.
// `POST /_test/status` gives it a whole status to say instead (#259: a
// machine service with its list). `/_test/reset` puts it back to an older
// service, on.
export const SERVICE = {
  at: `${routed.ip}:18790`,
  device: "dc-e2e-device",
  machine: "e2e-rack",
  token: "e2e-".padEnd(24, "s"),
  tokenFile: resolve(run, "service.token"),
} as const;

// An intercom hub under the same contract (#198): status only (no config,
// no schema), with `links`, one per leg. Its box also stands under the test
// device's. `POST /_test/link?id=<leg>&health=<word>` sets a leg's health,
// `POST /_test/reset` puts every leg back to "ok". It also says whether a
// production runs (#259): `POST /_test/live?on=1`.
export const INTERCOM = {
  at: `${routed.ip}:18791`,
  phone: "phone-e2e",
} as const;

// vdisplay's shape (#197; config v2 since vstack v0.1.42, #227; v0.1.46
// since #267): a double serving vdisplay's own schema and sources
// (`e2e/fixtures/vdisplay-*.json`, the same files the unit tests read), its
// box under the test device's too. A screen per HDMI connector; a screen's
// mode lists within its card and its connector. `GET /_test/agents` gives
// the User-Agent of every request it had, `GET /_test/puts` every PUT body
// as sent; `POST /_test/reset` puts its first config back.
export const VDISPLAY = {
  at: `${routed.ip}:18792`,
} as const;

// A rig service that serves no settings (#202), as strih-tally's lamps'
// port: its status is JSON, `/api/config` and `/api/schema` answer 426 with
// the WebSocket server's text. Its box stands on the Video view with its
// lights' legs. It takes tally numbers (#246): lights B (WiFi, cam5) and C
// (a cambox's, cam2), A wanted on cam7 with no light; `SET-ID-OF` over a
// WebSocket on the same port. `GET /_test/heard` lists what it was sent,
// `POST /_test/reset` puts its lights back.
export const NOSETTINGS = {
  at: `${routed.ip}:18794`,
  app: "e2e-tally",
} as const;

// The venue's event set (#294, `[[event]]` in the suite's config): the
// rig service's double (`display`, ok while it answers and is on: its
// health is warn), the test device, the OBS stand-in node and its JPEG XS
// input from the camera (frames received grow every read), and a Dante
// device nobody runs (`missing`, its device `missingDevice`), and the
// camera's port on the stand-in switch (`link`) and the test device's by
// its Dante name (`deviceLink`), so the
// strip's event tile shows in every spec: grey, "1 not ready", and red,
// naming it, while a production runs (#345).
export const EVENT = {
  display: "e2e display",
  device: "test device",
  obs: "OBS",
  line: "camera line",
  missing: "stage display",
  missingDevice: "dc-e2e-stage-display",
  link: "camera link",
  deviceLink: "test device link",
} as const;

// Who works in the hall's two sets (#406, `[[lock]]` in the suite's
// config): only `locks.spec.ts` takes them.
export const LOCKS = { band: "band-live", master: "master-live" } as const;

// dev1's rig server (#259 step 3): `startRig` in global-setup.ts speaks
// its contract. `POST /rig-test/start {venue, minutes}` with the box's
// bearer token answers 202 `{id}`, a second start of that venue while one
// runs 409 in words, a wrong token 401; `{venue, kind: "check"}` runs a check,
// whose report names cam2's intercom, and the inputs `POST /_test/wrong`
// gave as `wrong_inputs` (`{inputs, agoS}`: the check ended that long ago;
// none said before it); `{venue, kind: "cameras"}` puts
// those back (`POST /_test/old`: a rig server from before the checks, which
// asks such a start for its minutes); `GET /rig-test.json` lists every
// venue's runs and who holds each venue (`leases`). A run lasts `runMs`
// whatever its minutes, then its report (verdict fail: its readiness step
// names two machines off). A report and a holder of `other` are always
// listed: the box shows only its own venue's, which nobody holds. `GET
// /_test/starts` lists what each start sent (token right or not, venue,
// kind, minutes); `POST /_test/lease` puts its body in place of the `leases` part
// (`{}`: a rig server that does not say them); `POST /_test/reset` forgets
// the suite's runs and that. `token` is a low-entropy test value, never a
// real one.
export const RIG = {
  at: "127.0.0.1:18890",
  venue: "e2e",
  other: "far-venue",
  token: "e2e-rig-".padEnd(24, "r"),
  tokenFile: resolve(run, "rig-test.token"),
  runMs: 12_000,
} as const;

// Two MikroTik switches (#215): `e2e/fake-switch.ts` stands in for them on
// e2e1 (`isolated.sh`'s 10.198.0.11 and .12), announcing by MNDP to the
// server's address there and answering SNMP v2c with `community` only.
// `sw1` ether1 holds the test device's NIC (every dstack device of the
// suite runs on e2e0), ether2 the `mover` (an Audinate MAC) until
// `POST http://${control}/_test/move?to=sw2` puts it on `sw2` ether5,
// whose FCS errors rise; `sw2` ether3 holds `cam`; sfp-sfpplus1 joins them.
export const SWITCHES = {
  sw1: "e2e-sw1",
  sw1Ip: "10.198.0.11",
  sw2: "e2e-sw2",
  sw2Ip: "10.198.0.12",
  lan: "10.198.0.1",
  community: "e2e-community",
  mover: "00:1d:c1:00:00:42",
  cam: "e0:4c:68:01:02:03",
  control: "127.0.0.1:18793",
} as const;

// The web UI's own TLS (#247): the server listens with TLS on the routed
// address and on loopback (`[tls] listen`: a box's LAN address and the
// tunnel's origin), for `name`. Its certificate is in its store before it
// starts (`examples/store_certificate`, a test CA of the run, written to
// `caPem`, which the spec trusts); there is no token file.
export const TLS = {
  port: 18443,
  name: "dc-e2e.example.org",
  // The page's older name (`[tls] also`, #197).
  older: "dc-e2e-old.example.org",
  tokenFile: resolve(run, "no.token"),
  store: resolve(run, "tls"),
  caPem: resolve(run, "tls-ca.pem"),
  // A LAN client: a request from another of the namespace's addresses
  // (`isolated.sh`'s fifth). One from the routed address itself is the box
  // asking its own address, never a LAN client.
  lanClient: "10.199.0.6",
} as const;
