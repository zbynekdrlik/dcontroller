import { test, expect, chromium, type ConsoleMessage } from "@playwright/test";
import { readFileSync, statSync } from "node:fs";
import { createHash, X509Certificate } from "node:crypto";
import { request as httpsRequest } from "node:https";
import type { PeerCertificate, TLSSocket } from "node:tls";
import { resolve } from "node:path";
import { FAR, TLS, nav, routed } from "../env";

// The web UI's own TLS (#247): the suite's server listens with TLS on the
// routed address (a box's LAN address) and on loopback (the tunnel's
// origin), with the certificate it got by DNS-01 from the ACME and
// Cloudflare doubles (`acme_double`, the unit tests' doubles, started
// before it). Node's TLS client checks each listener's chain against the
// test CA and its name; the browser only skips the errors of a chain that
// carries the test CA's or the served leaf's key (Chromium's SPKI allow
// list checks neither the chain nor the name), never every error.

const VERSION_RE = /^v\d+\.\d+\.\d+(-dev\.\d+)?(\s\([0-9a-f]{7}\))?$/;

type Listen = { addr: string; bound: boolean; error: string | null };
type TlsStatus = {
  name: string;
  source: "issued" | "self-signed";
  not_after: number;
  days_left: number;
  listen: Listen[];
  cert_error: string | null;
  store_error: string | null;
  last_attempt: number | null;
  last_issued: number | null;
  error: string | null;
  failures: number;
  next_attempt: number | null;
};
type Health = { status: string; version: string; tls?: TlsStatus };

// One request over TLS to `host`:TLS.port for TLS.name (SNI and the name
// checked), trusting only `ca`, from `from` when given (a LAN client's
// address): the answer and the certificate served.
function overTls(
  host: string,
  ca: string,
  path: string,
  method = "GET",
  body?: string,
  headers: Record<string, string> = {},
  from?: string,
): Promise<{ status: number; text: string; cert: PeerCertificate }> {
  return new Promise((done, fail) => {
    const req = httpsRequest(
      {
        host,
        port: TLS.port,
        servername: TLS.name,
        ca,
        path,
        method,
        headers: { ...(body ? { "content-type": "application/json" } : {}), ...headers },
        agent: false,
        ...(from ? { localAddress: from } : {}),
      },
      (res) => {
        const cert = (res.socket as TLSSocket).getPeerCertificate();
        let text = "";
        res.setEncoding("utf8");
        res.on("data", (c) => (text += c));
        res.on("end", () => done({ status: res.statusCode ?? 0, text, cert }));
      },
    );
    req.on("error", fail);
    req.end(body);
  });
}

// The SHA-256 of a certificate's public key (SPKI), base64: what
// Chromium's `--ignore-certificate-errors-spki-list` names.
function spki(pem: string): string {
  const der = new X509Certificate(pem).publicKey.export({ type: "spki", format: "der" });
  return createHash("sha256").update(der).digest("base64");
}

test.describe("own TLS", () => {
  test("the server gets its certificate by DNS-01 and the page loads over https", async ({ request, page }) => {
    test.setTimeout(120_000);
    // The keeper's first attempt runs at the start: the doubles answer it.
    let status: TlsStatus | undefined;
    await expect
      .poll(
        async () => {
          const h = (await (await request.get("/healthz")).json()) as Health;
          status = h.tls;
          return status?.source;
        },
        { timeout: 60_000 },
      )
      .toBe("issued");
    const s = status!;
    expect(s.name).toBe(TLS.name);
    expect(s.listen).toEqual([
      { addr: `${routed.ip}:${TLS.port}`, bound: true, error: null },
      { addr: `127.0.0.1:${TLS.port}`, bound: true, error: null },
    ]);
    expect([s.error, s.failures, s.cert_error, s.store_error, s.next_attempt]).toEqual([null, 0, null, null, null]);
    expect(s.last_issued).not.toBeNull();
    expect(s.last_attempt).not.toBeNull();
    expect(s.days_left).toBeGreaterThan(30);

    // Stored: the key and the chain in one owner-only file.
    expect(statSync(resolve(TLS.store, "tls.pem")).mode & 0o777).toBe(0o600);

    // Both listeners serve it, checked against the test CA and the name.
    const ca = readFileSync(TLS.caPem, "utf8");
    for (const host of [routed.ip, "127.0.0.1"]) {
      const got = await overTls(host, ca, "/healthz");
      expect(got.status, host).toBe(200);
      expect(got.cert.subjectaltname, host).toBe(`DNS:${TLS.name}`);
      expect(Math.round(Date.parse(got.cert.valid_to) / 1000), host).toBe(s.not_after);
      const h = JSON.parse(got.text) as Health;
      expect(h.tls?.source, host).toBe("issued");
      expect(h.tls?.not_after, host).toBe(s.not_after);
    }
    // A LAN client (another address than the listener's, not loopback) is
    // not the box: the far bridge's host route refuses it. The box asking
    // its own LAN address is the box: that route goes on to its own checks.
    const plan = JSON.stringify({ sender: FAR.sender, old: FAR.device, new: "e2e-tls-never" });
    const lan = await overTls(routed.ip, ca, "/api/far/plan", "POST", plan, {}, TLS.lanClient);
    expect(lan.status).toBe(200);
    expect(JSON.parse(lan.text)).toMatchObject({ ok: false, message: "only a far bridge on this box asks this" });
    const own = await overTls(routed.ip, ca, "/api/far/plan", "POST", plan, {}, routed.ip);
    expect(JSON.parse(own.text).message ?? "").not.toBe("only a far bridge on this box asks this");
    // A write from the LAN with a forged Access user is logged under the
    // client's address (a forget of a name nobody knows: 404, logged).
    const nobody = "e2e-tls-nobody";
    const forget = await overTls(
      routed.ip,
      ca,
      "/api/forget",
      "POST",
      JSON.stringify({ device: nobody }),
      { "cf-access-authenticated-user-email": "boss@example.org" },
      TLS.lanClient,
    );
    expect(forget.status).toBe(404);
    const log = (await (await request.get("/api/changes")).json()) as { rx_device: string; user: string }[];
    expect(log.find((e) => e.rx_device === nobody)?.user).toBe(`lan:${TLS.lanClient}`);

    // A browser that trusts nothing extra refuses the certificate: the
    // listener serves the test CA's, not one any browser takes.
    await expect(page.goto(`https://${routed.ip}:${TLS.port}/healthz`)).rejects.toThrow(/ERR_CERT/);

    // A browser that skips the errors of a chain carrying the test CA's key
    // (or the served leaf's) opens the page by its name on the routed
    // address. Chromium's allow list checks neither the chain nor the name:
    // node's check above did.
    const leaf = await overTls(routed.ip, ca, "/healthz");
    const leafPem = `-----BEGIN CERTIFICATE-----\n${leaf.cert.raw.toString("base64")}\n-----END CERTIFICATE-----\n`;
    const browser = await chromium.launch({
      args: [
        `--host-resolver-rules=MAP ${TLS.name} ${routed.ip}`,
        `--ignore-certificate-errors-spki-list=${spki(ca)},${spki(leafPem)}`,
      ],
    });
    try {
      const tlsPage = await browser.newPage();
      const msgs: string[] = [];
      tlsPage.on("console", (m: ConsoleMessage) => {
        if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
      });
      tlsPage.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
      const origin = `https://${TLS.name}:${TLS.port}`;
      await tlsPage.goto(`${origin}/#map`);
      const label = tlsPage.getByTestId("version");
      await expect(label).toHaveText(VERSION_RE);
      const api = await tlsPage.evaluate(() => fetch("/api/version").then((r) => r.text()));
      expect((await label.textContent())?.trim()).toBe(api.trim());
      // The page works there: the menu goes to another page.
      await nav(tlsPage, "clock");
      await expect(tlsPage).toHaveURL(/#clock$/);
      // The status the page's origin serves names the certificate.
      const h = (await tlsPage.evaluate(() => fetch("/healthz").then((r) => r.json()))) as Health;
      expect([h.tls?.name, h.tls?.source, h.tls?.not_after]).toEqual([TLS.name, "issued", s.not_after]);
      // A secure context: the service worker runs there too.
      const scope = await tlsPage.evaluate(async () => (await navigator.serviceWorker.ready).scope);
      expect(scope).toBe(`${origin}/`);
      expect(msgs).toEqual([]);
    } finally {
      await browser.close();
    }
  });
});
