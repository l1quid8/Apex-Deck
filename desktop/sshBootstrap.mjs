import { readFileSync } from 'node:fs';
import { channel } from './channel.mjs';
import { daemonArchitecture, stableDaemonAsset } from '../shared/ssh-bootstrap/stableDaemonAsset.mjs';

const RELEASES = 'https://github.com/l1quid8/Apex-Deck/releases';
const script = name => readFileSync(new URL(`../shared/ssh-bootstrap/${name}`, import.meta.url), 'utf8');
const posixProbe = script('probe.sh');
const windowsProbe = script('probe.ps1');
const posixStart = script('start.sh');
const windowsStart = script('start.ps1');
const posixInstall = script('install.sh');
const windowsInstall = script('install.ps1');

export const shellQuote = text => `'${text.replace(/'/g, `'\\''`)}'`;
const powershellQuote = text => `'${text.replace(/'/g, "''")}'`;
const powershellCommand = body => `powershell.exe -NoLogo -NoProfile -NonInteractive -EncodedCommand ${Buffer.from(body, 'utf16le').toString('base64')}`;
const powershellVars = fields => Object.entries(fields).map(([name, value]) => `$${name} = ${powershellQuote(value)}\n`).join('');
const shellVars = fields => Object.entries(fields).map(([name, value]) => `${name}=${shellQuote(value)}\n`).join('');
const powershellBootstrap = powershellCommand(
  "$ErrorActionPreference = 'Stop'; $source = [IO.StreamReader]::new([Console]::OpenStandardInput(), [Text.Encoding]::UTF8); & ([ScriptBlock]::Create($source.ReadToEnd())); exit $LASTEXITCODE",
);

export function bootstrapInvocation(script, os) {
  // Windows OpenSSH's default cmd.exe caps the remote command line. Send the
  // setup source through stdin and keep protocol attach on its own duplex pipe.
  if (os === 'Windows') return { command: powershellBootstrap, stdin: script };
  return { command: `sh -c ${shellQuote(script)}` };
}

export function probeCommand(command, windows = false) {
  const values = {
    apex_command: command === 'apex-daemon' && channel.nightly ? 'apex-daemon-nightly' : command,
    apex_default: channel.nightly ? 'apex-daemon-nightly' : 'apex-daemon',
    apex_product: channel.PRODUCT,
    apex_authority: channel.LINUX_ROOT,
  };
  if (windows) return powershellVars({ ...values, apex_windows_name: channel.WINDOWS_DAEMON }) + windowsProbe;
  return shellVars(values) + posixProbe;
}

export function installScript(asset, bin, os = 'Linux') {
  const fields = { apex_bin: bin, apex_url: asset.url, apex_hash: asset.sha256, apex_size: String(asset.size ?? '') };
  if (os === 'Windows') return powershellVars(fields) + windowsInstall;
  return shellVars({ ...fields, apex_os: os }) + posixInstall;
}

export function installerPath({ home, os }) {
  const name = os === 'Windows' ? channel.WINDOWS_DAEMON : (channel.nightly ? 'apex-daemon-nightly' : 'apex-daemon');
  if (os === 'Windows' && /^[a-z]:\\[^\p{Cc}]*$/iu.test(home)) return `${home}\\.local\\bin\\${name}`;
  if (os !== 'Windows' && /^\/[^\p{Cc}]*$/u.test(home)) return `${home}/.local/bin/${name}`;
  throw new Error('The server did not report a usable home directory.');
}

export function startScript(bin, os, expectedId = '') {
  if (os === 'Windows') {
    return powershellVars({
      apex_bin: bin,
      apex_task: channel.WINDOWS_TASK,
      apex_product: channel.PRODUCT,
      apex_windows_name: channel.WINDOWS_DAEMON,
      apex_windows_launcher: channel.WINDOWS_LAUNCHER,
      apex_expected_id: expectedId,
    }) + windowsStart;
  }
  return shellVars({
    apex_bin: bin,
    apex_os: os,
    apex_service: channel.nightly ? 'apex-daemon-nightly.service' : 'apex-daemon.service',
    apex_mac_agent: channel.MAC_AGENT,
    apex_product: channel.PRODUCT,
    apex_authority: channel.LINUX_ROOT,
    apex_expected_id: expectedId,
  }) + posixStart;
}

export function attachCommand(host) {
  if (host.sshOs === 'Windows') {
    return powershellCommand(`& ${powershellQuote(host.command)} --stdio --attach; exit $LASTEXITCODE`);
  }
  if (host.sshOs === 'Darwin' || host.sshOs === 'Linux') return `${shellQuote(host.command)} --stdio --attach`;
  return `${host.command} --stdio --attach`;
}

export async function daemonRelease(arch, signal, os = 'Linux', { fetchFeed = fetch, targetChannel = channel } = {}) {
  const architecture = daemonArchitecture(arch);
  if (!architecture) throw new Error('Automatic installation is unavailable for this processor.');
  if (targetChannel.nightly && os !== 'Linux') {
    throw new Error('Install Deck Nightly on the other machine, then check this connection again.');
  }
  const feedPath = targetChannel.nightly
    ? 'download/nightly/apex-deck-nightly-update-linux.json'
    : os === 'Windows' ? 'latest/download/apex-deck-update-windows.json' : 'latest/download/apex-deck-update.json';
  const signals = [AbortSignal.timeout(30000), ...(signal ? [signal] : [])];
  const response = await fetchFeed(`${RELEASES}/${feedPath}`, { signal: AbortSignal.any(signals) });
  if (!response.ok) throw new Error(`Couldn't read the Deck release list (${response.status}).`);
  const text = await response.text();
  if (text.length > 1024 * 1024) throw new Error('The release list is too large.');
  const feed = JSON.parse(text);
  if (os !== 'Linux') {
    try {
      const { version, name, sha256, size } = stableDaemonAsset(feed, os, architecture);
      return { url: `${RELEASES}/download/v${version}/${name}`, sha256, size };
    } catch (error) {
      throw new Error(`${error.message} Install Deck there, then check again.`);
    }
  }
  if (!/^\d+\.\d+\.\d+$/.test(feed?.version) || (feed.channel ?? 'stable') !== targetChannel.name) {
    throw new Error('The Deck release list has an invalid version or channel.');
  }
  let tag = `v${feed.version}`;
  if (targetChannel.nightly) {
    if (!/^[a-f0-9]{40}$/.test(feed.commit) || !/^nightly-[0-9]{8}-[a-f0-9]{7}$/.test(feed.tag)
        || !feed.tag.endsWith(feed.commit.slice(0, 7)) || feed.assetTag !== `nightly-linux-${feed.tag.slice('nightly-'.length)}`) {
      throw new Error('The Deck Nightly release list has no valid immutable Linux download.');
    }
    tag = feed.assetTag;
  }
  const asset = Array.isArray(feed.daemons)
    ? feed.daemons.find(entry => entry?.arch === architecture && (entry.os === undefined || entry.os === 'linux')) : null;
  if (typeof asset?.name !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(asset.name)
      || typeof asset.sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(asset.sha256)) {
    throw new Error('No verified Linux daemon is available for this machine. Install Deck there, then check again.');
  }
  return { url: `${RELEASES}/download/${tag}/${asset.name}`, sha256: asset.sha256, size: asset.size };
}
