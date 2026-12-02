import { stableDaemonAsset } from "../../shared/ssh-bootstrap/stableDaemonAsset.mjs";
import { hostChannelConfig, readUrl, shellQuote, type HostChannel } from "./sshScripts.ts";

export type DesktopSshOs = "Darwin" | "Windows";
export interface DesktopSshScripts {
  posixProbe: string;
  windowsProbe: string;
  posixInstall: string;
  windowsInstall: string;
}

export const desktopPlatformName = (os: DesktopSshOs): string => os === "Darwin" ? "macOS" : "Windows";

function powershell(script: string): string {
  let bytes = "";
  for (let i = 0; i < script.length; i++) {
    const unit = script.charCodeAt(i);
    bytes += String.fromCharCode(unit & 0xff, unit >>> 8);
  }
  return `powershell.exe -NoLogo -NoProfile -NonInteractive -EncodedCommand ${btoa(bytes)}`;
}

export const windowsPlatformProbe = powershell("if ([Environment]::OSVersion.Platform -ne 'Win32NT') { exit 1 }; [Console]::WriteLine('Windows')");

interface SshInvocation {
  command: string;
  stdin?: string;
}

const windowsLoader = powershell(
  "$ErrorActionPreference = 'Stop'; $line = [Console]::ReadLine(); $source = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($line)); & ([ScriptBlock]::Create($source)); exit $LASTEXITCODE",
);

function command(os: DesktopSshOs, script: string, values: Record<string, string> = {}): SshInvocation {
  if (os === "Darwin") {
    const assignments = Object.entries(values).map(([name, value]) => `${name}=${shellQuote(value)}\n`).join("");
    return { command: `sh -c ${shellQuote(assignments + script)}` };
  }
  const assignments = Object.entries(values).map(([name, value]) => `$${name} = '${value.replace(/'/g, "''")}'\n`).join("");
  // Windows OpenSSH may start in cmd.exe, which limits command length.
  // Native exec writes stdin without closing it, so delimit the script with a newline.
  let bytes = "";
  for (const byte of new TextEncoder().encode(assignments + script)) bytes += String.fromCharCode(byte);
  return { command: windowsLoader, stdin: `${btoa(bytes)}\n` };
}

export function desktopProbe(os: DesktopSshOs, channel: HostChannel, scripts: DesktopSshScripts): SshInvocation {
  const cfg = hostChannelConfig(channel);
  return command(os, os === "Windows" ? scripts.windowsProbe : scripts.posixProbe, {
    apex_command: cfg.daemon,
    apex_default: cfg.daemon,
    apex_product: cfg.product,
    apex_windows_name: `${cfg.daemon}.exe`,
  });
}

export function desktopInstall(os: DesktopSshOs, arch: string, home: string, feedText: string, releases: string, scripts: DesktopSshScripts): SshInvocation {
  if (feedText.length > 1024 * 1024) throw new Error("The Deck release list is too large.");
  let feed: unknown;
  try { feed = JSON.parse(feedText); } catch { throw new Error("The Deck release list could not be read."); }
  const asset = stableDaemonAsset(feed, os, arch);
  const windows = os === "Windows";
  if (!(windows ? /^[a-z]:\\[^\p{Cc}]*$/iu : /^\/[^\p{Cc}]*$/u).test(home)) {
    throw new Error("The SSH account did not report a usable home directory.");
  }
  return command(os, windows ? scripts.windowsInstall : scripts.posixInstall, {
    apex_bin: windows ? `${home}\\.local\\bin\\apex-daemon.exe` : `${home}/.local/bin/apex-daemon`,
    apex_url: `${releases}/download/v${asset.version}/${asset.name}`,
    apex_hash: asset.sha256,
    apex_size: String(asset.size),
    apex_os: os,
  });
}

export function desktopFeedCommand(os: DesktopSshOs, releases: string, releaseTag?: string): SshInvocation {
  const feedName = os === "Windows" ? "apex-deck-update-windows.json" : "apex-deck-update.json";
  const url = `${releases}/${releaseTag ? `download/${releaseTag}` : "latest/download"}/${feedName}`;
  if (os === "Darwin") return { command: readUrl(url) };
  return command(os, `$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$feed = Invoke-WebRequest -UseBasicParsing -Uri $apex_url -TimeoutSec 30
$bytes = [Text.Encoding]::UTF8.GetBytes([string]$feed.Content)
$out = [Console]::OpenStandardOutput()
$out.Write($bytes, 0, $bytes.Length)
$out.Flush()
`, { apex_url: url });
}
