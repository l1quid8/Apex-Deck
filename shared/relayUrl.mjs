/** Built-in official relays trusted without extra confirmation. */
export const RELAY = "https://connect.apexdeck.ai/";
export const LEGACY_RELAY = "https://apex-terminal.xyz/";
export const OFFICIAL_RELAYS = Object.freeze([RELAY, LEGACY_RELAY]);

function badIpv4(a, b, c, d) {
  if (a === 0 && b === 0 && c === 0 && d === 0) return true; // unspecified
  if (a === 127) return true; // loopback
  if (a === 169 && b === 254) return true; // link-local / cloud metadata
  if (a === 255 && b === 255 && c === 255 && d === 255) return true; // broadcast
  if (a >= 224 && a <= 239) return true; // multicast
  return false;
}

function parseIpv4(text) {
  if (!/^(?:0|[1-9]\d{0,2})(?:\.(?:0|[1-9]\d{0,2})){3}$/.test(text)) return null;
  const parts = text.split(".").map(Number);
  return parts.every((n) => n >= 0 && n <= 255) ? parts : null;
}

function parseIpv6Groups(canonicalBracketed) {
  const inner = canonicalBracketed.slice(1, -1);
  if (inner.includes("::")) {
    const [leftRaw, rightRaw] = inner.split("::");
    const left = leftRaw ? leftRaw.split(":") : [];
    const right = rightRaw ? rightRaw.split(":") : [];
    const missing = 8 - (left.length + right.length);
    if (missing < 1) return null;
    return [...left, ...Array(missing).fill("0"), ...right].map((g) => parseInt(g, 16));
  }
  const parts = inner.split(":");
  return parts.length === 8 ? parts.map((g) => parseInt(g, 16)) : null;
}

function badIpv6(groups) {
  if (!groups || groups.length !== 8 || groups.some((n) => !Number.isInteger(n) || n < 0 || n > 0xffff)) return true;
  const allZero = groups.every((g) => g === 0);
  if (allZero) return true; // ::
  if (groups.slice(0, 7).every((g) => g === 0) && groups[7] === 1) return true; // ::1
  if ((groups[0] & 0xff00) === 0xff00) return true; // multicast ff00::/8
  if ((groups[0] & 0xffc0) === 0xfe80) return true; // link-local fe80::/10
  // IPv4-mapped ::ffff:a.b.c.d
  if (groups.slice(0, 5).every((g) => g === 0) && groups[5] === 0xffff) {
    const a = (groups[6] >> 8) & 0xff;
    const b = groups[6] & 0xff;
    const c = (groups[7] >> 8) & 0xff;
    const d = groups[7] & 0xff;
    if (badIpv4(a, b, c, d)) return true;
  }
  return false;
}

function parsePort(text) {
  if (!/^[1-9]\d{0,4}$/.test(text)) return null;
  const n = Number(text);
  return n >= 1 && n <= 65535 ? n : null;
}

/**
 * Validate and canonicalize a relay server URL (`https://<host>[:port]/`).
 * Mirrors `apex_pairing::normalize_relay_url`. Returns `null` when invalid.
 */
export function normalizeRelayUrl(input) {
  if (typeof input !== "string") return null;
  const trimmed = input.trim();
  if (!trimmed || /[\x00-\x1f\x7f\s@?#\\]/.test(trimmed)) return null;
  const sep = trimmed.indexOf("://");
  if (sep <= 0) return null;
  const scheme = trimmed.slice(0, sep).toLowerCase();
  if (scheme !== "https") return null;
  const afterScheme = trimmed.slice(sep + 3);
  if (!afterScheme) return null;
  const slash = afterScheme.indexOf("/");
  const authority = slash >= 0 ? afterScheme.slice(0, slash) : afterScheme;
  const path = slash >= 0 ? afterScheme.slice(slash + 1) : "";
  if (!authority || path !== "") return null;

  let canonicalHost;
  let port = null;
  if (authority.startsWith("[")) {
    const end = authority.indexOf("]");
    if (end < 0) return null;
    const addrRaw = authority.slice(1, end);
    const rest = authority.slice(end + 1);
    if (!addrRaw || !/^[0-9a-fA-F:.]+$/.test(addrRaw)) return null;
    if (rest !== "") {
      if (!rest.startsWith(":")) return null;
      port = parsePort(rest.slice(1));
      if (port === null) return null;
    }
    let parsedHost;
    try {
      parsedHost = new URL(`https://[${addrRaw}]/`).hostname;
    } catch {
      return null;
    }
    if (!parsedHost.startsWith("[") || !parsedHost.endsWith("]")) return null;
    if (badIpv6(parseIpv6Groups(parsedHost))) return null;
    canonicalHost = parsedHost;
  } else {
    const colon = authority.lastIndexOf(":");
    let hostRaw = authority;
    if (colon >= 0) {
      hostRaw = authority.slice(0, colon);
      if (hostRaw.includes(":")) return null;
      port = parsePort(authority.slice(colon + 1));
      if (port === null) return null;
    }
    const ipv4 = parseIpv4(hostRaw);
    if (ipv4) {
      if (badIpv4(ipv4[0], ipv4[1], ipv4[2], ipv4[3])) return null;
      canonicalHost = ipv4.join(".");
    } else {
      const host = (hostRaw.endsWith(".") ? hostRaw.slice(0, -1) : hostRaw).toLowerCase();
      if (!host || host.length > 253 || host === "localhost" || host.endsWith(".localhost")) return null;
      const labels = host.split(".");
      if (labels.length < 2) return null;
      if (!labels.every((l) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(l))) return null;
      if (/^\d+$/.test(labels[labels.length - 1])) return null;
      canonicalHost = host;
    }
  }
  return port !== null && port !== 443 ? `https://${canonicalHost}:${port}/` : `https://${canonicalHost}/`;
}

export function isOfficialRelay(url) {
  const canonical = normalizeRelayUrl(url);
  return canonical !== null && OFFICIAL_RELAYS.includes(canonical);
}
