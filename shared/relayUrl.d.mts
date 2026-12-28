export declare const RELAY: "https://connect.apexdeck.ai/";
export declare const LEGACY_RELAY: "https://apex-terminal.xyz/";
export declare const OFFICIAL_RELAYS: readonly ["https://connect.apexdeck.ai/", "https://apex-terminal.xyz/"];
export declare function normalizeRelayUrl(input: unknown): string | null;
export declare function isOfficialRelay(url: unknown): boolean;
