export function daemonArchitecture(architecture?: string): "x86_64" | "arm64" | undefined;
export function stableDaemonAsset(feed: unknown, os: "Darwin" | "Windows", arch: string): {
  version: string;
  name: string;
  sha256: string;
  size: number;
};
