import { describe, expect, test } from 'bun:test';
import * as crypto from 'node:crypto';
import * as fs from 'node:fs';
import * as http from 'node:http';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import {
  assertPublicUrl,
  isPrivateIp,
  resolvePublicHost,
  startBrowserSidecar,
  startEgressProxy,
  type DnsLookupFn,
} from './server';

function sendRawHttp(port: number, rawRequest: string): Promise<string> {
  return new Promise((resolve, reject) => {
    const sock = net.connect({ host: '127.0.0.1', port }, () => {
      sock.write(rawRequest);
    });
    let out = '';
    sock.on('data', (chunk) => {
      out += chunk.toString('utf8');
    });
    sock.on('end', () => resolve(out));
    sock.on('error', reject);
  });
}

function sendRpc(socketPath: string, payload: unknown): Promise<Record<string, unknown>> {
  return new Promise((resolve, reject) => {
    const client = net.createConnection(socketPath);
    let data = '';
    client.on('connect', () => {
      client.write(`${JSON.stringify(payload)}\n`);
    });
    client.on('data', (chunk) => {
      data += chunk.toString('utf8');
    });
    client.on('end', () => {
      resolve(JSON.parse(data.trim()) as Record<string, unknown>);
    });
    client.on('error', reject);
  });
}

describe('browser-ts isolated sidecar', () => {
  test('blocks private, loopback, metadata and non-http URLs', async () => {
    expect(isPrivateIp('127.0.0.1')).toBe(true);
    expect(isPrivateIp('169.254.169.254')).toBe(true);
    expect(isPrivateIp('192.168.0.10')).toBe(true);
    expect(isPrivateIp('100.64.1.2')).toBe(true);
    expect(isPrivateIp('::1')).toBe(true);
    expect(isPrivateIp('::ffff:127.0.0.1')).toBe(true);
    expect(isPrivateIp('::ffff:7f00:1')).toBe(true);
    expect(isPrivateIp('::ffff:a9fe:a9fe')).toBe(true);
    expect(isPrivateIp('64:ff9b::7f00:1')).toBe(true);
    expect(isPrivateIp('64:ff9b:1::8.8.8.8')).toBe(true);
    expect(isPrivateIp('fec0::1')).toBe(true);
    expect(isPrivateIp('2001::1')).toBe(true);
    expect(isPrivateIp('5f00::1')).toBe(true);
    expect(isPrivateIp('2002:7f00:0001::1')).toBe(true);
    expect(isPrivateIp('93.184.216.34')).toBe(false);

    await expect(assertPublicUrl('http://127.0.0.1:4747/api/v1/slots')).rejects.toThrow(/SSRF/);
    await expect(assertPublicUrl('http://0.0.0.1:4747/')).rejects.toThrow(/SSRF/);
    await expect(assertPublicUrl('http://[::ffff:127.0.0.1]:4747/api/v1/slots')).rejects.toThrow(/SSRF/);
    await expect(assertPublicUrl('http://[::ffff:169.254.169.254]/latest')).rejects.toThrow(/SSRF/);
    await expect(assertPublicUrl('http://169.254.169.254/latest')).rejects.toThrow(/SSRF/);
    await expect(assertPublicUrl('file:///etc/passwd')).rejects.toThrow(/protocol/);
    await expect(assertPublicUrl('http://localhost:8765/status')).rejects.toThrow(/SSRF/);
    await expect(assertPublicUrl('http://localhost.:8765/status')).rejects.toThrow(/SSRF/);
    await expect(resolvePublicHost('[::1].')).rejects.toThrow(/SSRF/);
    await expect(resolvePublicHost('[2606:4700:4700::1111%lo0]')).rejects.toThrow(/SSRF/);
  });

  test('egress proxy requires auth, blocks TTL=0 DNS rebinding, and pins TCP connect to validated IP', async () => {
    // Upstream HTTP server (simulated async public origin reached via injected connect shim)
    const upstreamHttp = http.createServer((req, res) => {
      setTimeout(() => {
        const payload = JSON.stringify({
          host: req.headers.host,
          path: req.url,
          leakedProxyAuth: req.headers['proxy-authorization'] ?? null,
        });
        res.writeHead(200, {
          'Content-Type': 'application/json',
          'Content-Length': String(Buffer.byteLength(payload)),
        });
        res.end(payload);
      }, 25);
    });
    await new Promise<void>((resolve) => upstreamHttp.listen(0, '127.0.0.1', resolve));
    const upstreamPort = (upstreamHttp.address() as net.AddressInfo).port;

    // Upstream raw TCP echo server for CONNECT tunnel verification
    const echoServer = net.createServer((sock) => {
      sock.on('data', (d) => sock.write(Buffer.from(`ECHO:${d.toString('utf8')}`)));
    });
    await new Promise<void>((resolve) => echoServer.listen(0, '127.0.0.1', resolve));
    const echoPort = (echoServer.address() as net.AddressInfo).port;

    // Simulate TTL=0 DNS rebinding:
    // - `rebind.attacker`: call 1 -> public IP, call 2 -> 127.0.0.1
    // - `pinned.example`: call 1 -> 93.184.216.34, call 2 -> 127.0.0.1 (must NEVER be called twice!)
    let rebindCalls = 0;
    let pinnedHttpCalls = 0;
    let pinnedTlsCalls = 0;
    const lookup: DnsLookupFn = async (host) => {
      if (host === 'rebind.attacker') {
        rebindCalls += 1;
        return rebindCalls === 1
          ? [{ address: '93.184.216.34', family: 4 }]
          : [{ address: '127.0.0.1', family: 4 }];
      }
      if (host === 'pinned-http.example') {
        pinnedHttpCalls += 1;
        return pinnedHttpCalls === 1
          ? [{ address: '93.184.216.34', family: 4 }]
          : [{ address: '127.0.0.1', family: 4 }];
      }
      if (host === 'pinned-tls.example') {
        pinnedTlsCalls += 1;
        return pinnedTlsCalls === 1
          ? [{ address: '93.184.216.34', family: 4 }]
          : [{ address: '127.0.0.1', family: 4 }];
      }
      if (host === 'mixed-dual.attacker') {
        return [
          { address: '93.184.216.34', family: 4 },
          { address: '169.254.169.254', family: 4 },
        ];
      }
      throw new Error(`unexpected lookup: ${host}`);
    };

    const dialedTargets: Array<{ host: string; port: number; family?: number }> = [];
    const proxy = await startEgressProxy({
      lookup,
      connect: (opts) => {
        dialedTargets.push(opts);
        // Only redirect the pinned public test IP to our local test servers.
        if (opts.host === '93.184.216.34' && opts.port === 8080) {
          return net.connect({ host: '127.0.0.1', port: upstreamPort });
        }
        if (opts.host === '93.184.216.34' && opts.port === 443) {
          return net.connect({ host: '127.0.0.1', port: echoPort });
        }
        throw new Error(`unexpected dial target: ${opts.host}:${opts.port}`);
      },
    });

    const authHeader = `Basic ${Buffer.from(`${proxy.username}:${proxy.password}`).toString('base64')}`;

    try {
      // 1. Rejects missing or wrong Proxy-Authorization on both HTTP and CONNECT.
      const unauthHttp = await sendRawHttp(
        proxy.port,
        'GET http://pinned-http.example:8080/hi HTTP/1.1\r\nHost: pinned-http.example:8080\r\nConnection: close\r\n\r\n',
      );
      expect(unauthHttp).toContain('407 Proxy Authentication Required');

      const unauthConnect = await sendRawHttp(
        proxy.port,
        'CONNECT pinned-tls.example:443 HTTP/1.1\r\nHost: pinned-tls.example:443\r\n\r\n',
      );
      expect(unauthConnect).toContain('407 Proxy Authentication Required');

      // 2. TTL=0 DNS rebinding attack: pre-check (`assertPublicUrl`) gets public IP (call 1),
      //    then proxy lookup gets 127.0.0.1 (call 2) -> proxy blocks with 403 and NEVER dials!
      await expect(assertPublicUrl('http://rebind.attacker:8080/secret', lookup)).resolves.toBeDefined();
      const rebindResp = await sendRawHttp(
        proxy.port,
        `GET http://rebind.attacker:8080/secret HTTP/1.1\r\nHost: rebind.attacker:8080\r\nProxy-Authorization: ${authHeader}\r\nConnection: close\r\n\r\n`,
      );
      expect(rebindResp).toContain('403 Forbidden');
      expect(rebindResp).toContain('SSRF');
      expect(dialedTargets.length).toBe(0);

      // 3. Mixed public + metadata DNS response is rejected fail-closed.
      const mixedResp = await sendRawHttp(
        proxy.port,
        `CONNECT mixed-dual.attacker:443 HTTP/1.1\r\nHost: mixed-dual.attacker:443\r\nProxy-Authorization: ${authHeader}\r\n\r\n`,
      );
      expect(mixedResp).toContain('403 Forbidden');
      expect(dialedTargets.length).toBe(0);

      // 4. Direct loopback / IPv4-mapped IPv6 / zone-ID / bracketed-dot CONNECT is blocked with 403.
      const v6Loop = await sendRawHttp(
        proxy.port,
        `CONNECT [::ffff:127.0.0.1]:4747 HTTP/1.1\r\nHost: [::ffff:127.0.0.1]:4747\r\nProxy-Authorization: ${authHeader}\r\n\r\n`,
      );
      expect(v6Loop).toContain('403 Forbidden');
      const v6Zone = await sendRawHttp(
        proxy.port,
        `CONNECT [2606:4700:4700::1111%lo0]:443 HTTP/1.1\r\nHost: [2606:4700:4700::1111%lo0]:443\r\nProxy-Authorization: ${authHeader}\r\n\r\n`,
      );
      expect(v6Zone).toContain('403 Forbidden');
      const v6TrailingDot = await sendRawHttp(
        proxy.port,
        `CONNECT [::1].:4747 HTTP/1.1\r\nHost: [::1].:4747\r\nProxy-Authorization: ${authHeader}\r\n\r\n`,
      );
      expect(v6TrailingDot).toContain('400 Bad Request');

      // 4b. Request smuggling guards: reject pipelined GET body & CL+TE ambiguity.
      const pipelinedSmuggle = await sendRawHttp(
        proxy.port,
        `GET http://pinned-http.example:8080/a HTTP/1.1\r\nHost: pinned-http.example:8080\r\nProxy-Authorization: ${authHeader}\r\n\r\nGET http://127.0.0.1:4747/smuggled HTTP/1.1\r\nHost: 127.0.0.1:4747\r\n\r\n`,
      );
      expect(pipelinedSmuggle).toContain('400 Bad Request');
      const clTeSmuggle = await sendRawHttp(
        proxy.port,
        `POST http://pinned-http.example:8080/a HTTP/1.1\r\nHost: pinned-http.example:8080\r\nProxy-Authorization: ${authHeader}\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n`,
      );
      expect(clTeSmuggle).toContain('400 Bad Request');
      expect(dialedTargets.length).toBe(0);

      // 5. Valid HTTP request resolves DNS ONCE, dials exact pinned IP literal `93.184.216.34`,
      //    preserves `Host:` header, and strips `Proxy-Authorization`.
      const okHttp = await sendRawHttp(
        proxy.port,
        `GET http://pinned-http.example:8080/hello?x=1 HTTP/1.1\r\nHost: pinned-http.example:8080\r\nProxy-Authorization: ${authHeader}\r\nConnection: close\r\n\r\n`,
      );
      expect(okHttp).toContain('200 OK');
      expect(pinnedHttpCalls).toBe(1);
      expect(dialedTargets[0]).toEqual({ host: '93.184.216.34', port: 8080, family: 4 });
      const bodyJson = JSON.parse(okHttp.slice(okHttp.indexOf('\r\n\r\n') + 4)) as {
        host: string;
        path: string;
        leakedProxyAuth: string | null;
      };
      expect(bodyJson.host).toBe('pinned-http.example:8080');
      expect(bodyJson.path).toBe('/hello?x=1');
      expect(bodyJson.leakedProxyAuth).toBeNull();

      // 6. Valid CONNECT tunnel resolves DNS ONCE, dials exact pinned IP literal, and tunnels bytes.
      const tunneled = await new Promise<string>((resolve, reject) => {
        const sock = net.connect({ host: '127.0.0.1', port: proxy.port }, () => {
          sock.write(
            `CONNECT pinned-tls.example:443 HTTP/1.1\r\nHost: pinned-tls.example:443\r\nProxy-Authorization: ${authHeader}\r\n\r\n`,
          );
        });
        let stage = 0;
        let buf = '';
        sock.on('data', (chunk) => {
          buf += chunk.toString('utf8');
          if (stage === 0 && buf.includes('\r\n\r\n')) {
            expect(buf).toContain('200 Connection Established');
            stage = 1;
            buf = '';
            sock.write('PING_TUNNEL');
          } else if (stage === 1 && buf.includes('ECHO:PING_TUNNEL')) {
            sock.end();
            resolve(buf);
          }
        });
        sock.on('error', reject);
      });
      expect(tunneled).toContain('ECHO:PING_TUNNEL');
      expect(pinnedTlsCalls).toBe(1);
      expect(dialedTargets[1]).toEqual({ host: '93.184.216.34', port: 443, family: 4 });
    } finally {
      await proxy.close();
      await new Promise<void>((resolve) => upstreamHttp.close(() => resolve()));
      await new Promise<void>((resolve) => echoServer.close(() => resolve()));
    }
  });

  test('enforces socket token auth, responds to ping and auto-closes on idle', async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'nexus-browser-test-'));
    const sock = path.join(dir, 'browser.sock');
    let idled = false;

    const testAuth = crypto.randomUUID();
    const handle = await startBrowserSidecar({
      socketPath: sock,
      token: testAuth,
      idleSecs: 1,
      onIdle: () => {
        idled = true;
      },
    });

    const unauth = await sendRpc(sock, {
      jsonrpc: '2.0',
      id: 1,
      method: 'ping',
      params: { token: 'wrong' },
    });
    expect((unauth.error as { message: string }).message).toBe('unauthorized');

    const ok = await sendRpc(sock, {
      jsonrpc: '2.0',
      id: 2,
      method: 'ping',
      params: { token: testAuth },
    });
    expect((ok.result as { ok: boolean }).ok).toBe(true);
    expect((ok.result as { browser_launched: boolean }).browser_launched).toBe(false);

    // act_steps validates step count and SSRF guard before opening any browser page.
    const emptySteps = await sendRpc(sock, {
      jsonrpc: '2.0',
      id: 3,
      method: 'act_steps',
      params: { token: testAuth, url: 'https://example.com', steps: [] },
    });
    expect((emptySteps.error as { message: string }).message).toContain('1..25');

    const ssrfSteps = await sendRpc(sock, {
      jsonrpc: '2.0',
      id: 4,
      method: 'act_steps',
      params: {
        token: testAuth,
        url: 'http://127.0.0.1:4747/api/v1/slots',
        steps: [{ type: 'extract_text' }],
      },
    });
    expect((ssrfSteps.error as { message: string }).message).toContain('SSRF');

    // Wait for 1s idle auto-shutdown to fire and clean up socket.
    await new Promise((r) => setTimeout(r, 1250));
    expect(idled).toBe(true);
    expect(fs.existsSync(sock)).toBe(false);

    await handle.close();
    fs.rmSync(dir, { recursive: true, force: true });
  });
});
