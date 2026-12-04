import type { Build } from "../hostFacts.ts";

/** Short commit stamp with optional -dirty suffix, or null when unavailable. */
export function formatBuildStamp(build: Build | null | undefined): string | null {
  const commit = build?.commit?.trim();
  if (!commit || commit === "unknown") return null;
  const short = commit.length > 12 ? commit.slice(0, 9) : commit;
  return `${short}${build?.dirty ? "-dirty" : ""}`;
}

/** App version and commit for Settings footer. */
export function formatAppBuildLine(version: string, build: Build | null | undefined): string {
  const stamp = formatBuildStamp(build);
  return stamp ? `Apex Deck ${version} (${stamp})` : `Apex Deck ${version}`;
}

/** Active Dev-HMR host line when running from a Vite dev server. */
export function formatDevServerLine(dev: boolean, locationHref: string | undefined): string | null {
  if (!dev || !locationHref) return null;
  try {
    const url = new URL(locationHref);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    return `Dev HMR · ${url.host}`;
  } catch {
    return null;
  }
}

/** Connected host daemon version and commit for Machine Detail. */
export function formatDaemonBuildLine(helper: string | null | undefined, build: Build | null | undefined): string | null {
  const version = typeof helper === "string" && helper.trim() ? helper.trim() : null;
  const stamp = formatBuildStamp(build);
  if (version && stamp) return `apex-daemon ${version} (${stamp})`;
  if (version) return `apex-daemon ${version}`;
  if (stamp) return `Daemon build ${stamp}`;
  return null;
}
