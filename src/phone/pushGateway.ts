// Stateless APNs push gateway client helpers for `https://push.apexdeck.ai`.
// On native iOS, registration goes through `ApexPushGateway.registerPushGateway`
// (`URLSession`, sealed bundle topic, no WebView CORS). Non-native tests fall
// back to `fetch`.

import { Capacitor, registerPlugin } from "@capacitor/core";

export const PUSH_GATEWAY_CAPABILITY = "push_gateway_v1";
export const DEFAULT_PUSH_GATEWAY_URL = "https://push.apexdeck.ai";
/** Refresh 30-day gateway receipts once they enter their final 7 days. */
export const RECEIPT_REFRESH_WINDOW_SECS = 7 * 24 * 60 * 60;
/** Minimum wait before retrying a failed `/v1/register` request for the same key and token. */
export const PUSH_GATEWAY_RETRY_MS = 60_000;

export const ALLOWED_PUSH_TOPICS = new Set([
  "dev.apexdeck.phone",
  "dev.apexdeck.phone.nightly",
]);

export type PushDeviceRecord = {
  token: string;
  addedAt: number;
  topic?: string;
  receiptExpiresAt?: number;
};

export type HostPushInfo = {
  hostKey: string;
  gatewayUrl: string;
  localApns: boolean;
};

export type PushReceiptGrant = {
  receipt: string;
  expiresAt: number;
  topic: string;
  appAttestVerified?: boolean;
};

export type NativePushGatewayPlugin = {
  registerPushGateway?: (options: {
    hostKey: string;
    deviceToken: string;
    gatewayUrl?: string;
  }) => Promise<{
    receipt?: string;
    expiresAt?: number;
    topic?: string;
    appAttestVerified?: boolean;
  }>;
};

let registeredGatewayPlugin: NativePushGatewayPlugin | null = null;

export function pushGatewayPlugin(): NativePushGatewayPlugin | undefined {
  const fromGlobal = (
    globalThis as unknown as { Capacitor?: { Plugins?: { ApexPushGateway?: NativePushGatewayPlugin } } }
  ).Capacitor?.Plugins?.ApexPushGateway;
  if (fromGlobal?.registerPushGateway) return fromGlobal;
  if (Capacitor.isPluginAvailable("ApexPushGateway")) {
    registeredGatewayPlugin ??= registerPlugin<NativePushGatewayPlugin>("ApexPushGateway");
    return registeredGatewayPlugin;
  }
  return undefined;
}

const HEX_64 = /^[0-9a-f]{64}$/i;
const HEX_TOKEN = /^[0-9a-f]{32,200}$/i;

export function normalizeHostKey(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return HEX_64.test(trimmed) ? trimmed.toLowerCase() : null;
}

export function normalizePushToken(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return HEX_TOKEN.test(trimmed) ? trimmed.toLowerCase() : null;
}

/**
 * Only allows the official `https://push.apexdeck.ai` gateway or a loopback
 * HTTP server (for automated tests). Rejects arbitrary hosts, paths, and credentials.
 */
export function allowedPushGatewayUrl(raw: string | undefined): string | null {
  const trimmed = (raw ?? DEFAULT_PUSH_GATEWAY_URL).trim().replace(/\/+$/, "");
  if (trimmed === DEFAULT_PUSH_GATEWAY_URL) return DEFAULT_PUSH_GATEWAY_URL;
  try {
    const parsed = new URL(trimmed);
    if (
      parsed.protocol !== "http:" ||
      parsed.username !== "" ||
      parsed.password !== "" ||
      parsed.search !== "" ||
      parsed.hash !== "" ||
      (parsed.pathname !== "" && parsed.pathname !== "/") ||
      !parsed.port
    ) {
      return null;
    }
    if (
      parsed.hostname !== "127.0.0.1" &&
      parsed.hostname !== "[::1]" &&
      parsed.hostname !== "::1" &&
      parsed.hostname !== "localhost"
    ) {
      return null;
    }
    return parsed.origin;
  } catch {
    return null;
  }
}

export function parseHostPushInfo(raw: unknown): HostPushInfo | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  const hostKey = normalizeHostKey(record.hostKey);
  const gatewayUrl = allowedPushGatewayUrl(
    typeof record.gatewayUrl === "string" ? record.gatewayUrl : DEFAULT_PUSH_GATEWAY_URL,
  );
  if (!hostKey || !gatewayUrl) return null;
  return {
    hostKey,
    gatewayUrl,
    localApns: record.localApns === true,
  };
}

export function findPushDevice(
  devices: PushDeviceRecord[] | undefined,
  token: string,
): PushDeviceRecord | undefined {
  const target = token.trim().toLowerCase();
  return devices?.find((device) => device.token.toLowerCase() === target);
}

/**
 * Whether the phone should call `personal_push_register` for this assistant.
 * In gateway mode, also refreshes when no receipt is saved or expiry is within 7 days.
 */
export function needsPushRegistration(
  devices: PushDeviceRecord[] | undefined,
  token: string,
  topic: string | undefined,
  gatewayMode: boolean,
  nowSecs = Math.floor(Date.now() / 1000),
): boolean {
  const device = findPushDevice(devices, token);
  if (!device) return true;
  if (topic && device.topic !== topic) return true;
  if (gatewayMode) {
    if (typeof device.receiptExpiresAt !== "number" || !Number.isFinite(device.receiptExpiresAt)) {
      return true;
    }
    if (device.receiptExpiresAt <= nowSecs + RECEIPT_REFRESH_WINDOW_SECS) {
      return true;
    }
  }
  return false;
}

export async function requestPushGatewayReceipt(params: {
  hostKey: string;
  deviceToken: string;
  topic: string;
  gatewayUrl?: string;
  nativePlugin?: NativePushGatewayPlugin | null;
  fetchImpl?: typeof fetch;
}): Promise<PushReceiptGrant> {
  const hostKey = normalizeHostKey(params.hostKey);
  const deviceToken = normalizePushToken(params.deviceToken);
  if (!hostKey) throw new Error("Invalid host push key.");
  if (!deviceToken) throw new Error("Invalid APNs device token.");
  if (!ALLOWED_PUSH_TOPICS.has(params.topic)) throw new Error("Unsupported APNs push topic.");
  const gatewayUrl = allowedPushGatewayUrl(params.gatewayUrl);
  if (!gatewayUrl) throw new Error("Unsupported push gateway URL.");

  // Native iOS bypasses WKWebView CORS and pins the topic from Bundle.main.
  if (params.nativePlugin?.registerPushGateway && gatewayUrl === DEFAULT_PUSH_GATEWAY_URL) {
    const result = await params.nativePlugin.registerPushGateway({
      hostKey,
      deviceToken,
      gatewayUrl,
    });
    const receipt = typeof result?.receipt === "string" ? result.receipt.trim() : "";
    const expiresAt = typeof result?.expiresAt === "number" ? result.expiresAt : NaN;
    const topic =
      typeof result?.topic === "string" && ALLOWED_PUSH_TOPICS.has(result.topic)
        ? result.topic
        : params.topic;
    if (!receipt || !Number.isInteger(expiresAt) || expiresAt <= 0) {
      throw new Error("Push gateway returned an invalid receipt.");
    }
    return {
      receipt,
      expiresAt,
      topic,
      ...(typeof result?.appAttestVerified === "boolean"
        ? { appAttestVerified: result.appAttestVerified }
        : {}),
    };
  }

  const doFetch = params.fetchImpl ?? globalThis.fetch;
  if (typeof doFetch !== "function") {
    throw new Error("Push gateway transport is unavailable.");
  }
  const response = await doFetch(`${gatewayUrl}/v1/register`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      hostKey,
      deviceToken,
      topic: params.topic,
      sandbox: false,
    }),
  });
  if (!response.ok) {
    throw new Error(`Push gateway answered ${response.status}.`);
  }
  const data = (await response.json()) as {
    ok?: unknown;
    receipt?: unknown;
    expiresAt?: unknown;
    topic?: unknown;
    appAttestVerified?: unknown;
  };
  const receipt = typeof data?.receipt === "string" ? data.receipt.trim() : "";
  const expiresAt = typeof data?.expiresAt === "number" ? data.expiresAt : NaN;
  const topic =
    typeof data?.topic === "string" && ALLOWED_PUSH_TOPICS.has(data.topic)
      ? data.topic
      : params.topic;
  if (data?.ok !== true || !receipt || !Number.isInteger(expiresAt) || expiresAt <= 0) {
    throw new Error("Push gateway returned an invalid receipt.");
  }
  return {
    receipt,
    expiresAt,
    topic,
    ...(typeof data?.appAttestVerified === "boolean"
      ? { appAttestVerified: data.appAttestVerified }
      : {}),
  };
}
