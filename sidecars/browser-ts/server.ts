/**
 * Isolated public-web Playwright sidecar for nexus-os (Track 2).
 *
 * - Lazy-spawned by `nexus-pc` on a mode 0600 Unix Domain Socket.
 * - Authenticated per request via constant-time `NEXUS_BROWSER_TOKEN`.
 * - Enforces strict SSRF protection including TTL=0 DNS rebinding defense:
 *   1. Scheme + DNS pre-validation (`assertPublicUrl`) + Playwright context
 *      route & WebSocket blocking.
 *   2. Mandatory local authenticating HTTP/CONNECT egress proxy bound to
 *      `127.0.0.1` with `--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1`,
 *      `--proxy-bypass-list=<-loopback>`, and `--disable-quic` so Chromium never
 *      resolves DNS directly; the proxy resolves each host once, rejects any
 *      private/special IP, and dials the exact validated IP literal directly.
 * - Never persists cookies or storage (ephemeral context closed per request).
 * - Auto-shuts down after `NEXUS_BROWSER_IDLE_SECS` (default 300s) -> 0 MB RAM idle.
 */

import * as crypto from 'node:crypto';
import * as dns from 'node:dns/promises';
import * as fs from 'node:fs';
import * as net from 'node:net';
import * as path from 'node:path';

const MAX_LINE_BYTES = 128 * 1024;
const MAX_PROXY_HEADER_BYTES = 64 * 1024;
const MAX_TEXT_CHARS = 32_000;
const MAX_AGGREGATE_CHARS = 180_000;
const NAV_TIMEOUT_MS = 20_000;
const STEP_TIMEOUT_MS = 10_000;
const ACT_STEPS_BUDGET_MS = 35_000;
const MAX_ACT_STEPS = 25;
const PROXY_CONNECT_TIMEOUT_MS = 15_000;
const PROXY_SOCKET_IDLE_TIMEOUT_MS = 30_000;

export type DnsLookupFn = (
  hostname: string,
  opts: { all: true },
) => Promise<Array<{ address: string; family: number }>>;

export type TcpConnectFn = (opts: { host: string; port: number; family?: number }) => net.Socket;

export interface ResolvedPublicHost {
  ip: string;
  family: 4 | 6;
}

export interface EgressProxyHandle {
  url: string;
  port: number;
  username: string;
  password: string;
  close: () => Promise<void>;
}

function parseIpv6ToGroups(raw: string): number[] | null {
  const withoutZone = raw.split('%')[0];
  let addr = withoutZone;
  // Convert trailing embedded dotted IPv4 (e.g., ::ffff:127.0.0.1) to 2 hex groups.
  const lastColon = addr.lastIndexOf(':');
  if (lastColon !== -1 && addr.slice(lastColon + 1).includes('.')) {
    const v4 = addr.slice(lastColon + 1).split('.').map(Number);
    if (v4.length !== 4 || v4.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) {
      return null;
    }
    const hi = ((v4[0] << 8) | v4[1]).toString(16);
    const lo = ((v4[2] << 8) | v4[3]).toString(16);
    addr = `${addr.slice(0, lastColon + 1)}${hi}:${lo}`;
  }
  const halves = addr.split('::');
  if (halves.length > 2) return null;
  const left = halves[0] ? halves[0].split(':') : [];
  const right = halves.length === 2 && halves[1] ? halves[1].split(':') : [];
  const missing = 8 - (left.length + right.length);
  if (halves.length === 1 ? missing !== 0 : missing < 0) return null;
  const all = [...left, ...Array<string>(Math.max(0, missing)).fill('0'), ...right];
  if (all.length !== 8) return null;
  const nums: number[] = [];
  for (const part of all) {
    if (!/^[0-9a-f]{1,4}$/.test(part)) return null;
    nums.push(Number.parseInt(part, 16));
  }
  return nums;
}

export function isPrivateIp(ip: string): boolean {
  const clean = ip.toLowerCase().replace(/^\[|\]$/g, '');
  if (clean.includes(':')) {
    const g = parseIpv6ToGroups(clean);
    if (!g) return true;
    // :: (unspecified) or ::1 (loopback)
    const firstSixZero = g[0] === 0 && g[1] === 0 && g[2] === 0 && g[3] === 0 && g[4] === 0 && g[5] === 0;
    if (firstSixZero && g[6] === 0 && (g[7] === 0 || g[7] === 1)) {
      return true;
    }
    // IPv4-mapped (::ffff:0:0/96), IPv4-compatible (::/96), IPv4-translated (::ffff:0:0:0/96),
    // and NAT64 well-known prefix (64:ff9b::/96)
    const isV4Mapped =
      g[0] === 0 && g[1] === 0 && g[2] === 0 && g[3] === 0 && g[4] === 0 && g[5] === 0xffff;
    const isV4Translated =
      g[0] === 0 && g[1] === 0 && g[2] === 0 && g[3] === 0 && g[4] === 0xffff && g[5] === 0;
    const isNat64 =
      g[0] === 0x0064 && g[1] === 0xff9b && g[2] === 0 && g[3] === 0 && g[4] === 0 && g[5] === 0;
    // NAT64 local-use prefix (64:ff9b:1::/48, RFC 8215) is always non-global.
    if (g[0] === 0x0064 && g[1] === 0xff9b && g[2] === 0x0001) {
      return true;
    }
    if (isV4Mapped || isV4Translated || isNat64 || firstSixZero) {
      const a = (g[6] >> 8) & 0xff;
      const b = g[6] & 0xff;
      const c = (g[7] >> 8) & 0xff;
      const d = g[7] & 0xff;
      return isPrivateIp(`${a}.${b}.${c}.${d}`);
    }
    // 6to4 (2002::/16) embeds an IPv4 address in groups 1 and 2
    if (g[0] === 0x2002) {
      const a = (g[1] >> 8) & 0xff;
      const b = g[1] & 0xff;
      const c = (g[2] >> 8) & 0xff;
      const d = g[2] & 0xff;
      return isPrivateIp(`${a}.${b}.${c}.${d}`);
    }
    // Discard-only (0100::/64), Teredo (2001::/32), benchmarking (2001:2::/48),
    // ORCHID/v2 (2001:10::/28, 2001:20::/28), documentation (2001:db8::/32, 3fff::/20),
    // and SRv6 internal SIDs (5f00::/16, RFC 9602)
    if (
      (g[0] === 0x0100 && g[1] === 0 && g[2] === 0 && g[3] === 0) ||
      (g[0] === 0x2001 &&
        (g[1] === 0x0000 ||
          (g[1] === 0x0002 && g[2] === 0x0000) ||
          (g[1] & 0xfff0) === 0x0010 ||
          (g[1] & 0xfff0) === 0x0020 ||
          g[1] === 0x0db8)) ||
      (g[0] === 0x3fff && (g[1] & 0xf000) === 0x0000) ||
      g[0] === 0x5f00
    ) {
      return true;
    }
    // Unique local (fc00::/7), link-local (fe80::/10), deprecated site-local (fec0::/10), multicast (ff00::/8)
    const first = g[0];
    if (
      (first & 0xfe00) === 0xfc00 ||
      (first & 0xffc0) === 0xfe80 ||
      (first & 0xffc0) === 0xfec0 ||
      (first & 0xff00) === 0xff00
    ) {
      return true;
    }
    return false;
  }
  const parts = clean.split('.').map(Number);
  if (parts.length !== 4 || parts.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) {
    return true;
  }
  const [a, b, c] = parts;
  return (
    a === 0 ||
    a === 10 ||
    a === 127 ||
    (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168) ||
    (a === 192 && b === 0 && (c === 0 || c === 2)) ||
    (a === 192 && b === 88 && c === 99) ||
    (a === 198 && (b === 18 || b === 19)) ||
    (a === 198 && b === 51 && c === 100) ||
    (a === 203 && b === 0 && c === 113) ||
    (a === 100 && b >= 64 && b <= 127) ||
    a >= 224
  );
}

const defaultLookup: DnsLookupFn = (hostname, opts) => dns.lookup(hostname, opts);
const defaultConnect: TcpConnectFn = (opts) => net.connect(opts);

/**
 * Resolves `rawHost` once, validates every returned address against `isPrivateIp`,
 * and returns a single pinned public IP literal + address family so the caller can
 * connect directly to that IP without a second DNS lookup (defeating TTL=0 DNS rebinding).
 */
export async function resolvePublicHost(
  rawHost: string,
  lookup: DnsLookupFn = defaultLookup,
): Promise<ResolvedPublicHost> {
  const trimmed = rawHost.trim().toLowerCase();
  if (!trimmed || /[%\s/\\@]/.test(trimmed)) {
    throw new Error(`SSRF blocked invalid host: ${rawHost}`);
  }
  const withoutTrailingDots = trimmed.replace(/\.+$/, '');
  const bare = withoutTrailingDots.replace(/^\[|\]$/g, '').replace(/\.+$/, '');
  if (
    !bare ||
    bare.includes('[') ||
    bare.includes(']') ||
    bare === 'localhost' ||
    bare.endsWith('.localhost') ||
    bare.endsWith('.local') ||
    bare.endsWith('.internal')
  ) {
    throw new Error(`SSRF blocked private host: ${bare || rawHost}`);
  }
  const ipVersion = net.isIP(bare);
  if (ipVersion !== 0) {
    if (isPrivateIp(bare)) {
      throw new Error(`SSRF blocked non-public IP: ${bare}`);
    }
    return { ip: bare, family: ipVersion as 4 | 6 };
  }
  const resolved = await lookup(bare, { all: true });
  if (resolved.length === 0) {
    throw new Error(`DNS returned no addresses for ${bare}`);
  }
  for (const addr of resolved) {
    if (isPrivateIp(addr.address)) {
      throw new Error(`SSRF blocked host ${bare} resolving to private IP ${addr.address}`);
    }
  }
  const preferred = resolved.find((r) => r.family === 4 && !r.address.includes(':')) ?? resolved[0];
  const family: 4 | 6 = preferred.family === 6 || preferred.address.includes(':') ? 6 : 4;
  return { ip: preferred.address, family };
}

export async function assertPublicUrl(
  rawUrl: string,
  lookup: DnsLookupFn = defaultLookup,
): Promise<URL> {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl.trim());
  } catch {
    throw new Error(`invalid URL: ${rawUrl}`);
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    throw new Error(`blocked URL protocol: ${parsed.protocol}`);
  }
  await resolvePublicHost(parsed.hostname, lookup);
  return parsed;
}

export function constantTimeEqual(a: string, b: string): boolean {
  const ba = Buffer.from(a, 'utf8');
  const bb = Buffer.from(b, 'utf8');
  if (ba.length !== bb.length) {
    return false;
  }
  return crypto.timingSafeEqual(ba, bb);
}

const HOP_BY_HOP_HEADERS = new Set([
  'connection',
  'keep-alive',
  'proxy-authenticate',
  'proxy-authorization',
  'proxy-connection',
  'te',
  'trailers',
  'upgrade',
]);

function parseConnectAuthority(target: string): { host: string; port: number } | null {
  const trimmed = target.trim();
  if (!trimmed) return null;
  let host: string;
  let portStr: string;
  if (trimmed.startsWith('[')) {
    const closeIdx = trimmed.indexOf(']:');
    if (closeIdx === -1) return null;
    host = trimmed.slice(1, closeIdx);
    portStr = trimmed.slice(closeIdx + 2);
  } else {
    const firstColon = trimmed.indexOf(':');
    const lastColon = trimmed.lastIndexOf(':');
    if (firstColon === -1 || firstColon !== lastColon) return null;
    host = trimmed.slice(0, lastColon);
    portStr = trimmed.slice(lastColon + 1);
  }
  if (!host || !/^[1-9][0-9]{0,4}$/.test(portStr)) return null;
  const port = Number(portStr);
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
  return { host, port };
}

const PROTECTED_FRAMING_HEADERS = new Set(['content-length', 'transfer-encoding', 'host']);
const HTTP_TOKEN_RE = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

type PlainHttpBodyMode =
  | { kind: 'none' }
  | { kind: 'length'; remaining: number }
  | { kind: 'chunked' };

interface ParsedProxyHead {
  method: string;
  target: string;
  headers: Array<[string, string]>;
  proxyAuth: string | undefined;
  bodyMode: PlainHttpBodyMode;
  rest: Buffer;
}

function parseProxyHead(buf: Buffer, sepIdx: number): ParsedProxyHead | null {
  if (sepIdx > MAX_PROXY_HEADER_BYTES) return null;
  const headText = buf.subarray(0, sepIdx).toString('latin1');
  const lines = headText.split('\r\n');
  if (lines.length === 0) return null;
  const parts = lines[0].split(' ');
  if (parts.length !== 3) return null;
  const [method, target, version] = parts;
  if (!/^[A-Z]+$/.test(method) || !target || !/^HTTP\/1\.[01]$/.test(version)) {
    return null;
  }
  const headers: Array<[string, string]> = [];
  let proxyAuth: string | undefined;
  let hasTransferEncoding = false;
  let contentLength: number | undefined;
  let hostCount = 0;
  for (let i = 1; i < lines.length; i += 1) {
    const line = lines[i];
    if (!line) continue;
    const colon = line.indexOf(':');
    if (colon <= 0) return null;
    const name = line.slice(0, colon);
    const value = line.slice(colon + 1).trim();
    if (!HTTP_TOKEN_RE.test(name) || /[\r\n]/.test(value)) return null;
    const lower = name.toLowerCase();
    if (lower === 'proxy-authorization') {
      // Fail closed if duplicate Proxy-Authorization headers are sent.
      proxyAuth = proxyAuth === undefined ? value : '';
    } else if (lower === 'transfer-encoding') {
      if (hasTransferEncoding || value.toLowerCase() !== 'chunked') return null;
      hasTransferEncoding = true;
    } else if (lower === 'content-length') {
      if (!/^\d+$/.test(value)) return null;
      const parsedLen = Number(value);
      if (!Number.isSafeInteger(parsedLen) || parsedLen < 0) return null;
      if (contentLength !== undefined && contentLength !== parsedLen) return null;
      contentLength = parsedLen;
    } else if (lower === 'host') {
      hostCount += 1;
      if (hostCount > 1) return null;
    }
    headers.push([name, value]);
  }
  if (hasTransferEncoding && contentLength !== undefined) return null;
  const bodyMode: PlainHttpBodyMode = hasTransferEncoding
    ? { kind: 'chunked' }
    : contentLength !== undefined && contentLength > 0
      ? { kind: 'length', remaining: contentLength }
      : { kind: 'none' };
  return {
    method,
    target,
    headers,
    proxyAuth,
    bodyMode,
    rest: buf.subarray(sepIdx + 4),
  };
}

function buildSanitizedHttpHead(
  method: string,
  parsed: URL,
  rawHeaders: Array<[string, string]>,
): string {
  const dynamicHop = new Set<string>();
  for (const [k, v] of rawHeaders) {
    if (k.toLowerCase() === 'connection') {
      for (const item of v.split(',')) {
        const lower = item.trim().toLowerCase();
        // Never allow client `Connection:` to strip framing headers (`Content-Length` / `Transfer-Encoding`).
        if (lower && !PROTECTED_FRAMING_HEADERS.has(lower)) {
          dynamicHop.add(lower);
        }
      }
    }
  }
  const pathWithQuery = `${parsed.pathname || '/'}${parsed.search}`;
  const outLines = [`${method} ${pathWithQuery} HTTP/1.1`, `Host: ${parsed.host}`];
  for (const [k, v] of rawHeaders) {
    const lower = k.toLowerCase();
    if (HOP_BY_HOP_HEADERS.has(lower) || dynamicHop.has(lower) || lower === 'host') {
      continue;
    }
    outLines.push(`${k}: ${v}`);
  }
  outLines.push('Connection: close', '', '');
  return outLines.join('\r\n');
}

/**
 * Forwards strictly one framed HTTP/1.1 request body (Content-Length or chunked)
 * from `clientSock` to `upstream` with backpressure and strict trailer validation.
 * Keeps `upstream` open after the request body finishes (no premature TCP FIN) so
 * async HTTP origins can respond normally before closing via `Connection: close`.
 */
function forwardSingleHttpBody(
  clientSock: net.Socket,
  upstream: net.Socket,
  bodyMode: PlainHttpBodyMode,
  initialRest: Buffer,
): boolean {
  if (bodyMode.kind === 'none') {
    if (initialRest.length > 0) return false;
    return true;
  }

  let finished = false;
  const finishBody = (listener: (chunk: Buffer) => void) => {
    finished = true;
    clientSock.off('data', listener);
    clientSock.pause();
  };

  const writeWithBackpressure = (data: Buffer): boolean => {
    const ok = upstream.write(data);
    if (!ok && !finished && !clientSock.destroyed) {
      clientSock.pause();
      upstream.once('drain', () => {
        if (!finished && !clientSock.destroyed && !upstream.destroyed) {
          clientSock.resume();
        }
      });
    }
    return ok;
  };

  if (bodyMode.kind === 'length') {
    let remaining = bodyMode.remaining;
    if (initialRest.length > remaining) return false;
    if (initialRest.length > 0) {
      remaining -= initialRest.length;
      if (remaining === 0) {
        finished = true;
        upstream.write(initialRest);
        return true;
      }
      writeWithBackpressure(initialRest);
    }
    if (remaining === 0) {
      finished = true;
      return true;
    }
    const onBody = (chunk: Buffer) => {
      if (finished || upstream.destroyed || remaining <= 0) return;
      const toSend = chunk.length > remaining ? chunk.subarray(0, remaining) : chunk;
      remaining -= toSend.length;
      if (remaining === 0) {
        finishBody(onBody);
        upstream.write(toSend);
        return;
      }
      writeWithBackpressure(toSend);
    };
    clientSock.on('data', onBody);
    clientSock.once('end', () => {
      finishBody(onBody);
    });
    if (upstream.writableNeedDrain) {
      upstream.once('drain', () => {
        if (!finished && !clientSock.destroyed && !upstream.destroyed) clientSock.resume();
      });
    } else {
      clientSock.resume();
    }
    return true;
  }

  // Strictly framed `Transfer-Encoding: chunked` single-request forwarder.
  let buf = Buffer.alloc(0);
  let state: 'size' | 'data' | 'crlf' | 'trailer' | 'done' = 'size';
  let chunkBytesLeft = 0;

  const validateAndForwardTrailers = (trailerBytes: Buffer): boolean => {
    const text = trailerBytes.toString('latin1');
    const lines = text.split('\r\n');
    for (const line of lines) {
      if (!line || line.includes('\r') || line.includes('\n')) return false;
      const colon = line.indexOf(':');
      if (colon <= 0) return false;
      const name = line.slice(0, colon);
      if (!HTTP_TOKEN_RE.test(name)) return false;
      const lower = name.toLowerCase();
      if (PROTECTED_FRAMING_HEADERS.has(lower) || HOP_BY_HOP_HEADERS.has(lower)) {
        return false;
      }
    }
    return true;
  };

  const pump = (incoming: Buffer) => {
    if (state === 'done' || upstream.destroyed) return;
    buf = buf.length === 0 ? incoming : Buffer.concat([buf, incoming]);
    while (buf.length > 0 && state !== 'done') {
      if (state === 'size') {
        const crlf = buf.indexOf('\r\n');
        if (crlf === -1) {
          if (buf.length > 256) {
            upstream.destroy();
            clientSock.destroy();
          }
          return;
        }
        const line = buf.subarray(0, crlf).toString('latin1');
        if (line.includes('\n') || line.includes('\r')) {
          upstream.destroy();
          clientSock.destroy();
          return;
        }
        const semi = line.indexOf(';');
        const sizeHex = (semi === -1 ? line : line.slice(0, semi)).trim();
        if (!/^[0-9a-fA-F]{1,12}$/.test(sizeHex)) {
          upstream.destroy();
          clientSock.destroy();
          return;
        }
        const sz = Number.parseInt(sizeHex, 16);
        writeWithBackpressure(buf.subarray(0, crlf + 2));
        buf = buf.subarray(crlf + 2);
        if (sz === 0) {
          state = 'trailer';
        } else {
          chunkBytesLeft = sz;
          state = 'data';
        }
      } else if (state === 'data') {
        const take = Math.min(chunkBytesLeft, buf.length);
        writeWithBackpressure(buf.subarray(0, take));
        buf = buf.subarray(take);
        chunkBytesLeft -= take;
        if (chunkBytesLeft === 0) {
          state = 'crlf';
        }
      } else if (state === 'crlf') {
        if (buf.length < 2) return;
        if (buf[0] !== 0x0d || buf[1] !== 0x0a) {
          upstream.destroy();
          clientSock.destroy();
          return;
        }
        writeWithBackpressure(buf.subarray(0, 2));
        buf = buf.subarray(2);
        state = 'size';
      } else if (state === 'trailer') {
        if (buf.length >= 2 && buf[0] === 0x0d && buf[1] === 0x0a) {
          state = 'done';
          finishBody(pump);
          upstream.write(buf.subarray(0, 2));
          buf = Buffer.alloc(0);
          return;
        }
        const endTrailers = buf.indexOf('\r\n\r\n');
        if (endTrailers === -1) {
          if (buf.length > MAX_PROXY_HEADER_BYTES || buf.includes(0x0a)) {
            // Reject bare LF or oversized trailer section before waiting for CRLFCRLF.
            const nlIdx = buf.indexOf(0x0a);
            if (buf.length > MAX_PROXY_HEADER_BYTES || (nlIdx !== -1 && (nlIdx === 0 || buf[nlIdx - 1] !== 0x0d))) {
              upstream.destroy();
              clientSock.destroy();
              return;
            }
          }
          return;
        }
        const trailerBlock = buf.subarray(0, endTrailers);
        if (!validateAndForwardTrailers(trailerBlock)) {
          upstream.destroy();
          clientSock.destroy();
          return;
        }
        state = 'done';
        finishBody(pump);
        upstream.write(buf.subarray(0, endTrailers + 4));
        buf = Buffer.alloc(0);
        return;
      }
    }
  };

  if (initialRest.length > 0) {
    pump(initialRest);
  }
  if (state !== 'done') {
    clientSock.on('data', pump);
    clientSock.once('end', () => {
      finishBody(pump);
    });
    if (upstream.writableNeedDrain) {
      upstream.once('drain', () => {
        if (!finished && !clientSock.destroyed && !upstream.destroyed) clientSock.resume();
      });
    } else {
      clientSock.resume();
    }
  }
  return true;
}

/**
 * Local loopback-only authenticating HTTP/CONNECT egress proxy built on raw TCP
 * sockets (`node:net`). Resolves each destination host ONCE, rejects private/special
 * IPs, and connects directly to the validated IP literal — closing the TTL=0 DNS
 * rebinding window in Playwright across both Bun and Node.
 */
export async function startEgressProxy(opts?: {
  lookup?: DnsLookupFn;
  connect?: TcpConnectFn;
  username?: string;
  password?: string;
  connectTimeoutMs?: number;
}): Promise<EgressProxyHandle> {
  const lookupFn = opts?.lookup ?? defaultLookup;
  const connectFn = opts?.connect ?? defaultConnect;
  const usingDefaultConnect = connectFn === defaultConnect;
  const username = opts?.username ?? 'nexus';
  const password = opts?.password ?? crypto.randomBytes(24).toString('hex');
  const connectTimeoutMs = opts?.connectTimeoutMs ?? PROXY_CONNECT_TIMEOUT_MS;
  const expectedAuth = `Basic ${Buffer.from(`${username}:${password}`, 'utf8').toString('base64')}`;

  const activeSockets = new Set<net.Socket>();
  const trackSocket = (sock: net.Socket) => {
    activeSockets.add(sock);
    sock.once('close', () => {
      activeSockets.delete(sock);
    });
  };

  const replyAndClose = (sock: net.Socket, rawResponse: string) => {
    if (sock.destroyed) return;
    const closeTimer = setTimeout(() => {
      if (!sock.destroyed) sock.destroy();
    }, 1_000);
    closeTimer.unref?.();
    sock.once('close', () => clearTimeout(closeTimer));
    sock.end(rawResponse, () => {
      clearTimeout(closeTimer);
      if (!sock.destroyed) sock.destroy();
    });
  };

  const server = net.createServer({ allowHalfOpen: true }, (clientSock) => {
    trackSocket(clientSock);
    clientSock.on('error', () => {});
    clientSock.setTimeout(PROXY_SOCKET_IDLE_TIMEOUT_MS, () => clientSock.destroy());

    let headBuf = Buffer.alloc(0);
    let headHandled = false;
    let replyInitiated = false;

    const sendErrorReply = (rawResponse: string) => {
      replyInitiated = true;
      replyAndClose(clientSock, rawResponse);
    };

    const onHeadData = (chunk: Buffer) => {
      if (headHandled) return;
      headBuf = headBuf.length === 0 ? chunk : Buffer.concat([headBuf, chunk]);
      const sepIdx = headBuf.indexOf('\r\n\r\n');
      if (sepIdx === -1) {
        if (headBuf.length > MAX_PROXY_HEADER_BYTES) {
          headHandled = true;
          clientSock.off('data', onHeadData);
          sendErrorReply('HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\n\r\n');
        }
        return;
      }
      if (sepIdx > MAX_PROXY_HEADER_BYTES) {
        headHandled = true;
        clientSock.off('data', onHeadData);
        sendErrorReply('HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\n\r\n');
        return;
      }

      headHandled = true;
      clientSock.off('data', onHeadData);
      clientSock.pause();

      const parsedHead = parseProxyHead(headBuf, sepIdx);
      if (!parsedHead) {
        sendErrorReply('HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n');
        return;
      }

      if (!parsedHead.proxyAuth || !constantTimeEqual(parsedHead.proxyAuth, expectedAuth)) {
        sendErrorReply(
          'HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm="nexus-browser"\r\nConnection: close\r\n\r\nProxy Authentication Required',
        );
        return;
      }

      void (async () => {
        let targetHost: string;
        let targetPort: number;
        let forwardHead: string | null = null;

        if (parsedHead.method === 'CONNECT') {
          const authority = parseConnectAuthority(parsedHead.target);
          if (!authority) {
            sendErrorReply('HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n');
            return;
          }
          targetHost = authority.host;
          targetPort = authority.port;
        } else {
          if (
            (parsedHead.bodyMode.kind === 'none' && parsedHead.rest.length > 0) ||
            (parsedHead.bodyMode.kind === 'length' &&
              parsedHead.rest.length > parsedHead.bodyMode.remaining)
          ) {
            sendErrorReply('HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n');
            return;
          }
          let parsedUrl: URL;
          try {
            parsedUrl = new URL(parsedHead.target);
          } catch {
            sendErrorReply('HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n');
            return;
          }
          if (parsedUrl.protocol !== 'http:') {
            sendErrorReply(
              'HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nSSRF blocked protocol\n',
            );
            return;
          }
          const port = parsedUrl.port ? Number(parsedUrl.port) : 80;
          if (!Number.isInteger(port) || port < 1 || port > 65535) {
            sendErrorReply('HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n');
            return;
          }
          targetHost = parsedUrl.hostname;
          targetPort = port;
          forwardHead = buildSanitizedHttpHead(parsedHead.method, parsedUrl, parsedHead.headers);
        }

        let resolved: ResolvedPublicHost;
        try {
          resolved = await resolvePublicHost(targetHost, lookupFn);
        } catch (err) {
          const msg = err instanceof Error ? err.message : 'SSRF blocked';
          sendErrorReply(
            `HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n${msg}\n`,
          );
          return;
        }

        if (clientSock.destroyed) return;

        let settled = false;
        let upstream: net.Socket;
        try {
          upstream = connectFn({
            host: resolved.ip,
            port: targetPort,
            family: resolved.family,
          });
        } catch {
          sendErrorReply('HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n');
          return;
        }
        trackSocket(upstream);

        const timer = setTimeout(() => {
          if (settled) return;
          settled = true;
          sendErrorReply('HTTP/1.1 504 Gateway Timeout\r\nConnection: close\r\n\r\n');
          upstream.destroy();
        }, connectTimeoutMs);

        upstream.setTimeout(PROXY_SOCKET_IDLE_TIMEOUT_MS, () => upstream.destroy());

        upstream.once('connect', () => {
          clearTimeout(timer);
          if (settled || clientSock.destroyed) {
            upstream.destroy();
            return;
          }
          if (usingDefaultConnect && upstream.remoteAddress && isPrivateIp(upstream.remoteAddress)) {
            settled = true;
            sendErrorReply('HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\nSSRF blocked\n');
            upstream.destroy();
            return;
          }
          settled = true;
          if (parsedHead.method === 'CONNECT') {
            clientSock.write('HTTP/1.1 200 Connection Established\r\n\r\n');
            if (parsedHead.rest.length > 0) {
              upstream.write(parsedHead.rest);
            }
            upstream.pipe(clientSock);
            clientSock.pipe(upstream);
            clientSock.resume();
          } else if (forwardHead !== null) {
            upstream.write(forwardHead);
            upstream.pipe(clientSock);
            if (
              !forwardSingleHttpBody(clientSock, upstream, parsedHead.bodyMode, parsedHead.rest)
            ) {
              sendErrorReply('HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n');
              upstream.destroy();
            }
          }
        });

        upstream.on('error', () => {
          clearTimeout(timer);
          if (!settled) {
            settled = true;
            sendErrorReply('HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n');
          } else if (!replyInitiated && !clientSock.destroyed) {
            clientSock.destroy();
          }
        });

        upstream.once('close', (hadError) => {
          clearTimeout(timer);
          if (replyInitiated || clientSock.destroyed) return;
          if (hadError) {
            clientSock.destroy();
          } else {
            // Allow buffered response bytes piped to a slow client to flush before closing.
            if (!clientSock.writableEnded) {
              clientSock.end();
            }
            const drainTimer = setTimeout(() => {
              if (!clientSock.destroyed) clientSock.destroy();
            }, 5_000);
            drainTimer.unref?.();
            clientSock.once('finish', () => {
              clearTimeout(drainTimer);
              if (!clientSock.destroyed) clientSock.destroy();
            });
            clientSock.once('close', () => clearTimeout(drainTimer));
          }
        });

        clientSock.once('close', () => {
          clearTimeout(timer);
          if (!upstream.destroyed) upstream.destroy();
        });
      })();
    };

    clientSock.on('data', onHeadData);
  });

  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => resolve());
  });

  const addr = server.address();
  if (!addr || typeof addr === 'string') {
    server.close();
    throw new Error('failed to bind local egress proxy on 127.0.0.1');
  }
  const port = addr.port;
  let proxyClosed = false;

  return {
    url: `http://127.0.0.1:${port}`,
    port,
    username,
    password,
    close: async () => {
      if (proxyClosed) return;
      proxyClosed = true;
      for (const sock of activeSockets) {
        sock.destroy();
      }
      activeSockets.clear();
      await new Promise<void>((resolve) => server.close(() => resolve()));
    },
  };
}

interface PlaywrightContext {
  route(
    pattern: string,
    handler: (route: {
      request(): { url(): string };
      abort(code?: string): Promise<void>;
      continue(): Promise<void>;
    }) => Promise<void>,
  ): Promise<void>;
  routeWebSocket?(
    pattern: string,
    handler: (ws: { close(): Promise<void> }) => void,
  ): Promise<void>;
  on?(event: 'page', handler: (page: PlaywrightPage) => void): void;
  newPage(): Promise<PlaywrightPage>;
  close(): Promise<void>;
}

interface PlaywrightPage {
  goto(url: string, opts?: Record<string, unknown>): Promise<unknown>;
  url(): string;
  title(): Promise<string>;
  click(selector: string, opts?: Record<string, unknown>): Promise<void>;
  fill(selector: string, value: string, opts?: Record<string, unknown>): Promise<void>;
  press(selector: string, key: string, opts?: Record<string, unknown>): Promise<void>;
  keyboard: { press(key: string): Promise<void> };
  waitForSelector(selector: string, opts?: Record<string, unknown>): Promise<unknown>;
  waitForTimeout(ms: number): Promise<void>;
  screenshot(opts?: Record<string, unknown>): Promise<Uint8Array>;
  evaluate<T, A = void>(fn: (arg: A) => T, arg?: A): Promise<T>;
  close?(): Promise<void>;
}

interface PlaywrightBrowser {
  isConnected?(): boolean;
  newContext(opts?: Record<string, unknown>): Promise<PlaywrightContext>;
  close(): Promise<void>;
}

export interface BrowserStep {
  type: 'goto' | 'click' | 'fill' | 'press' | 'wait' | 'extract_text' | 'extract_links' | 'screenshot';
  url?: string;
  selector?: string;
  value?: string;
  key?: string;
  ms?: number;
  full_page?: boolean;
}

export interface ServerHandle {
  socketPath: string;
  close: () => Promise<void>;
}

export async function startBrowserSidecar(opts: {
  socketPath: string;
  token: string;
  idleSecs: number;
  artifactsDir?: string;
  onIdle?: () => void;
}): Promise<ServerHandle> {
  const { socketPath, token, idleSecs, artifactsDir, onIdle } = opts;
  fs.mkdirSync(path.dirname(socketPath), { recursive: true, mode: 0o700 });
  if (fs.existsSync(socketPath)) {
    fs.unlinkSync(socketPath);
  }

  let browser: PlaywrightBrowser | null = null;
  let browserPromise: Promise<PlaywrightBrowser> | null = null;
  let egressProxy: EgressProxyHandle | null = null;
  let egressProxyPromise: Promise<EgressProxyHandle> | null = null;
  let idleTimer: ReturnType<typeof setTimeout> | null = null;
  let activeRequests = 0;
  let closed = false;

  const ensureEgressProxy = async (): Promise<EgressProxyHandle> => {
    if (closed) throw new Error('browser sidecar closed');
    if (egressProxy) return egressProxy;
    if (!egressProxyPromise) {
      egressProxyPromise = startEgressProxy()
        .then(async (handle) => {
          if (closed) {
            await handle.close().catch(() => {});
            throw new Error('browser sidecar closed');
          }
          egressProxy = handle;
          return handle;
        })
        .finally(() => {
          egressProxyPromise = null;
        });
    }
    return egressProxyPromise;
  };

  const ensureBrowser = async (): Promise<PlaywrightBrowser> => {
    if (closed) throw new Error('browser sidecar closed');
    if (browser && (browser.isConnected?.() ?? true)) return browser;
    browser = null;
    if (!browserPromise) {
      browserPromise = (async () => {
        const proxy = await ensureEgressProxy();
        const modName = 'playwright';
        const pw = (await import(modName)) as {
          chromium: { launch(o: Record<string, unknown>): Promise<PlaywrightBrowser> };
        };
        const launched = await pw.chromium.launch({
          headless: true,
          chromiumSandbox: true,
          proxy: {
            server: proxy.url,
            username: proxy.username,
            password: proxy.password,
            bypass: '<-loopback>',
          },
          args: [
            '--disable-dev-shm-usage',
            '--disable-quic',
            '--force-webrtc-ip-handling-policy=disable_non_proxied_udp',
            '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1',
          ],
        });
        if (closed) {
          await launched.close().catch(() => {});
          throw new Error('browser sidecar closed');
        }
        browser = launched;
        return launched;
      })().finally(() => {
        browserPromise = null;
      });
    }
    return browserPromise;
  };

  const runPage = async <T>(
    urlStr: string,
    extract: (page: PlaywrightPage) => Promise<T>,
    budgetMs = ACT_STEPS_BUDGET_MS,
  ): Promise<T> => {
    const safeUrl = await assertPublicUrl(urlStr);
    const b = await ensureBrowser();
    const ctx = await b.newContext({
      javaScriptEnabled: true,
      acceptDownloads: false,
      serviceWorkers: 'block',
    });
    let timeoutHandle: ReturnType<typeof setTimeout> | null = null;
    try {
      // Enforce SSRF and WebSocket blocks at the CONTEXT level so popups (`target=_blank` /
      // `window.open`) and subframes can never escape network controls.
      if (ctx.routeWebSocket) {
        await ctx.routeWebSocket('**/*', (ws) => {
          void ws.close().catch(() => {});
        });
      }
      await ctx.route('**/*', async (route) => {
        try {
          await assertPublicUrl(route.request().url());
          await route.continue().catch(() => {});
        } catch {
          await route.abort('blockedbyclient').catch(() => {});
        }
      });
      let mainPage: PlaywrightPage | null = null;
      if (ctx.on) {
        ctx.on('page', (popup) => {
          if (mainPage && popup !== mainPage) {
            void popup.close?.().catch(() => {});
          }
        });
      }
      const page = await ctx.newPage();
      mainPage = page;

      const work = (async () => {
        await page.goto(safeUrl.toString(), {
          waitUntil: 'domcontentloaded',
          timeout: NAV_TIMEOUT_MS,
        });
        await assertPublicUrl(page.url());
        const out = await extract(page);
        await assertPublicUrl(page.url());
        return out;
      })();

      const timeoutPromise = new Promise<never>((_, reject) => {
        timeoutHandle = setTimeout(() => {
          void ctx.close().catch(() => {});
          reject(new Error(`browser request exceeded ${budgetMs}ms time budget`));
        }, budgetMs);
      });

      return await Promise.race([work, timeoutPromise]);
    } finally {
      if (timeoutHandle) clearTimeout(timeoutHandle);
      await ctx.close().catch(() => {});
    }
  };

  const handleRequest = async (raw: string): Promise<string> => {
    let req: { id?: unknown; method?: string; params?: Record<string, unknown> };
    try {
      req = JSON.parse(raw) as typeof req;
    } catch {
      return JSON.stringify({ jsonrpc: '2.0', id: null, error: { code: -32700, message: 'parse error' } });
    }
    const id = req.id ?? null;
    const provided = typeof req.params?.token === 'string' ? req.params.token : '';
    if (!provided || !constantTimeEqual(provided, token)) {
      return JSON.stringify({ jsonrpc: '2.0', id, error: { code: -32001, message: 'unauthorized' } });
    }

    try {
      switch (req.method) {
        case 'ping':
          return JSON.stringify({
            jsonrpc: '2.0',
            id,
            result: {
              ok: true,
              browser_launched: browser !== null,
              egress_proxy_running: egressProxy !== null,
              idle_secs: idleSecs,
            },
          });
        case 'fetch_text': {
          const url = String(req.params?.url ?? '');
          const result = await runPage(url, async (page) => {
            const title = await page.title();
            const text = await page.evaluate(() => document.body?.innerText ?? '');
            return {
              url,
              title,
              text: text.slice(0, MAX_TEXT_CHARS),
              truncated: text.length > MAX_TEXT_CHARS,
            };
          });
          return JSON.stringify({ jsonrpc: '2.0', id, result });
        }
        case 'extract_links': {
          const url = String(req.params?.url ?? '');
          const result = await runPage(url, async (page) => {
            const title = await page.title();
            const links = await page.evaluate(() =>
              Array.from(document.querySelectorAll('a[href]'))
                .slice(0, 100)
                .map((a) => ({
                  text: (a.textContent ?? '').trim().slice(0, 120),
                  href: (a as HTMLAnchorElement).href,
                })),
            );
            return { url, title, links };
          });
          return JSON.stringify({ jsonrpc: '2.0', id, result });
        }
        case 'act_steps': {
          const url = String(req.params?.url ?? '');
          const rawSteps = Array.isArray(req.params?.steps) ? (req.params?.steps as BrowserStep[]) : [];
          if (rawSteps.length === 0 || rawSteps.length > MAX_ACT_STEPS) {
            throw new Error(`steps must contain 1..${MAX_ACT_STEPS} entries (got ${rawSteps.length})`);
          }
          const deadline = Date.now() + ACT_STEPS_BUDGET_MS;
          const result = await runPage(url, async (page) => {
            const outputs: Record<string, unknown>[] = [];
            let aggregateChars = 0;
            for (const step of rawSteps) {
              if (Date.now() > deadline) {
                throw new Error('act_steps exceeded time budget');
              }
              switch (step.type) {
                case 'goto': {
                  const nextUrl = await assertPublicUrl(String(step.url ?? ''));
                  await page.goto(nextUrl.toString(), {
                    waitUntil: 'domcontentloaded',
                    timeout: NAV_TIMEOUT_MS,
                  });
                  await assertPublicUrl(page.url());
                  outputs.push({ type: 'goto', url: page.url(), title: await page.title() });
                  break;
                }
                case 'click': {
                  const sel = String(step.selector ?? '').trim();
                  if (!sel) throw new Error('click step requires selector');
                  await page.click(sel, { timeout: STEP_TIMEOUT_MS });
                  await assertPublicUrl(page.url());
                  outputs.push({ type: 'click', selector: sel, ok: true });
                  break;
                }
                case 'fill': {
                  const sel = String(step.selector ?? '').trim();
                  if (!sel) throw new Error('fill step requires selector');
                  await page.fill(sel, String(step.value ?? ''), { timeout: STEP_TIMEOUT_MS });
                  await assertPublicUrl(page.url());
                  outputs.push({ type: 'fill', selector: sel, ok: true });
                  break;
                }
                case 'press': {
                  const key = String(step.key ?? '').trim();
                  if (!key) throw new Error('press step requires key');
                  const sel = String(step.selector ?? '').trim();
                  if (sel) {
                    await page.press(sel, key, { timeout: STEP_TIMEOUT_MS });
                  } else {
                    await page.keyboard.press(key);
                  }
                  await assertPublicUrl(page.url());
                  outputs.push({ type: 'press', key, ok: true });
                  break;
                }
                case 'wait': {
                  const sel = String(step.selector ?? '').trim();
                  if (sel) {
                    await page.waitForSelector(sel, { timeout: STEP_TIMEOUT_MS });
                    await assertPublicUrl(page.url());
                    outputs.push({ type: 'wait', selector: sel, ok: true });
                  } else {
                    const rawMs = Number(step.ms ?? 500);
                    const safeMs = Number.isFinite(rawMs) ? rawMs : 500;
                    const ms = Math.min(Math.max(safeMs, 50), 10_000);
                    await page.waitForTimeout(ms);
                    await assertPublicUrl(page.url());
                    outputs.push({ type: 'wait', ms, ok: true });
                  }
                  break;
                }
                case 'extract_text': {
                  await assertPublicUrl(page.url());
                  const sel = String(step.selector ?? '').trim();
                  const txt = await page.evaluate((s: string) => {
                    const root = s ? document.querySelector(s) : document.body;
                    return (root as HTMLElement | null)?.innerText ?? '';
                  }, sel);
                  const room = Math.max(0, MAX_AGGREGATE_CHARS - aggregateChars);
                  const sliceLen = Math.min(MAX_TEXT_CHARS, room);
                  const sliced = txt.slice(0, sliceLen);
                  aggregateChars += sliced.length;
                  outputs.push({
                    type: 'extract_text',
                    selector: sel || 'body',
                    text: sliced,
                    truncated: txt.length > sliced.length,
                  });
                  break;
                }
                case 'extract_links': {
                  await assertPublicUrl(page.url());
                  const sel = String(step.selector ?? '').trim();
                  const rawLinks = await page.evaluate((s: string) => {
                    const root = s ? document.querySelector(s) : document;
                    if (!root) return [];
                    return Array.from(root.querySelectorAll('a[href]'))
                      .slice(0, 100)
                      .map((a) => ({
                        text: (a.textContent ?? '').trim().slice(0, 120),
                        href: ((a as HTMLAnchorElement).href ?? '').slice(0, 2048),
                      }));
                  }, sel);
                  const links: { text: string; href: string }[] = [];
                  for (const item of rawLinks) {
                    const itemLen = item.text.length + item.href.length;
                    if (aggregateChars + itemLen > MAX_AGGREGATE_CHARS) break;
                    aggregateChars += itemLen;
                    links.push(item);
                  }
                  outputs.push({ type: 'extract_links', count: links.length, links });
                  break;
                }
                case 'screenshot': {
                  await assertPublicUrl(page.url());
                  if (!artifactsDir) {
                    throw new Error('screenshot unavailable: NEXUS_BROWSER_ARTIFACTS_DIR not configured');
                  }
                  fs.mkdirSync(artifactsDir, { recursive: true, mode: 0o700 });
                  const fname = `browser_${Date.now()}_${crypto.randomBytes(4).toString('hex')}.png`;
                  const outPath = path.join(artifactsDir, fname);
                  await page.screenshot({
                    path: outPath,
                    fullPage: Boolean(step.full_page),
                    timeout: STEP_TIMEOUT_MS,
                  });
                  outputs.push({ type: 'screenshot', path: outPath });
                  break;
                }
                default:
                  throw new Error(`unsupported browser step type: ${String((step as { type?: unknown }).type)}`);
              }
            }
            const finalTitle = await page.title();
            const finalText = await page.evaluate(() => document.body?.innerText ?? '');
            const room = Math.max(0, MAX_AGGREGATE_CHARS - aggregateChars);
            const finalSlice = finalText.slice(0, Math.min(MAX_TEXT_CHARS, room));
            return {
              url: page.url(),
              title: finalTitle,
              steps_executed: outputs.length,
              outputs,
              final_text: finalSlice,
              truncated: finalText.length > finalSlice.length,
            };
          });
          return JSON.stringify({ jsonrpc: '2.0', id, result });
        }
        default:
          return JSON.stringify({
            jsonrpc: '2.0',
            id,
            error: { code: -32601, message: `unknown method: ${String(req.method)}` },
          });
      }
    } catch (err) {
      return JSON.stringify({
        jsonrpc: '2.0',
        id,
        error: { code: -32000, message: err instanceof Error ? err.message : String(err) },
      });
    }
  };

  const udsSockets = new Set<net.Socket>();
  const server = net.createServer((socket) => {
    udsSockets.add(socket);
    socket.once('close', () => udsSockets.delete(socket));
    socket.on('error', () => {});
    let buffer = '';
    socket.setTimeout(30_000, () => socket.destroy());
    socket.on('data', (chunk) => {
      buffer += chunk.toString('utf8');
      if (buffer.length > MAX_LINE_BYTES) {
        socket.end(
          `${JSON.stringify({ jsonrpc: '2.0', id: null, error: { code: -32600, message: 'frame too large' } })}\n`,
        );
        return;
      }
      const nl = buffer.indexOf('\n');
      if (nl === -1) return;
      const line = buffer.slice(0, nl);
      buffer = buffer.slice(nl + 1);
      activeRequests += 1;
      resetIdleTimer();
      void handleRequest(line)
        .then((resp) => {
          if (!socket.destroyed) {
            socket.end(`${resp}\n`);
          }
        })
        .finally(() => {
          activeRequests = Math.max(0, activeRequests - 1);
          resetIdleTimer();
        });
    });
  });

  const close = async (): Promise<void> => {
    if (closed) return;
    closed = true;
    if (idleTimer) clearTimeout(idleTimer);
    // Wait for any in-flight lazy launch before tearing down browser + egress proxy.
    if (browserPromise) {
      await browserPromise.catch(() => {});
    }
    if (egressProxyPromise) {
      await egressProxyPromise.catch(() => {});
    }
    if (browser) {
      await browser.close().catch(() => {});
      browser = null;
    }
    if (egressProxy) {
      await egressProxy.close().catch(() => {});
      egressProxy = null;
    }
    for (const sock of udsSockets) {
      sock.destroy();
    }
    udsSockets.clear();
    await new Promise<void>((resolve) => server.close(() => resolve()));
    if (fs.existsSync(socketPath)) {
      try {
        fs.unlinkSync(socketPath);
      } catch {
        // ignore cleanup race
      }
    }
  };

  const resetIdleTimer = () => {
    if (idleTimer) clearTimeout(idleTimer);
    idleTimer = setTimeout(() => {
      if (activeRequests > 0) {
        resetIdleTimer();
        return;
      }
      void close().then(() => onIdle?.());
    }, Math.max(1, idleSecs) * 1000);
  };

  const prevUmask = process.umask(0o077);
  try {
    await new Promise<void>((resolve, reject) => {
      server.once('error', reject);
      server.listen(socketPath, () => {
        fs.chmodSync(socketPath, 0o600);
        resolve();
      });
    });
  } finally {
    process.umask(prevUmask);
  }

  resetIdleTimer();
  return { socketPath, close };
}

if (import.meta.main) {
  const socketPath = process.env.NEXUS_BROWSER_SOCKET ?? './nexus-browser.sock';
  const token = process.env.NEXUS_BROWSER_TOKEN ?? '';
  const idleSecs = Number(process.env.NEXUS_BROWSER_IDLE_SECS ?? '300');
  if (!token) {
    console.error('NEXUS_BROWSER_TOKEN is required');
    process.exit(2);
  }
  const handle = await startBrowserSidecar({
    socketPath,
    token,
    idleSecs: Number.isFinite(idleSecs) && idleSecs > 0 ? idleSecs : 300,
    artifactsDir: process.env.NEXUS_BROWSER_ARTIFACTS_DIR || undefined,
    onIdle: () => process.exit(0),
  });
  const shutdown = () => {
    void handle.close().then(() => process.exit(0));
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);
}
